# 0686: Characters kit

Date: 2026-12-11. Status: accepted (KIT-9). Focuses 1 (modularity), 2 (limited context),
3 (performance).

The kits area has no spare number left (0670 to 0679 are all on packages), and a package
does not add a row to DECISIONS.md, so this record takes a spare number of the languages
area that no "Decisions" line lists, as the grid kit did (0684).

## Decision

- The kit `characters` is one script, `character.ts`, on a kinematic body with
  `CharacterController`, `CharacterInput` and a capsule `Collider`, and an input map with
  move, look (stick), mouse, jump, run, crouch and interact. Two prefabs: `first` (body and an
  eye child with a `Camera`) and `third` (body and a model child). `view` is `first` (the body
  faces the look) or `third` (the body turns toward its motion at `turn_speed`; moves are
  relative to the look). A game uses the script whole or imports `step(self, pad())` from it.
- The script sets the controller's speed, gravity and jump speed from `jump_height` and
  `jump_apex_seconds`, sets `CharacterOptions` (steps, slopes, snap, riding platforms) from
  its parameters, and each tick writes `CharacterInput` in the body's frame from its own
  ground velocity, which eases toward the input at `accel` and `decel` (`air_accel` in the
  air), and the body's rotation. The engine's controller does steps, slopes, ground snap and
  the jump.
- Crouch (hold, or `crouch_toggle`): the collider is the crouched capsule all the time
  (`crouch_height`). Standing, the kit keeps the standing head (from the crouch height up to
  `height`) out of the world with shape casts: the head slides along what it meets, a ceiling
  stops a rise, and a crouch ends only where an overlap finds room for the head. The eye
  child's height and the model child's scale ease over `crouch_seconds`.
- Look: yaw and pitch from the stick (`look_speed` degrees a second) and the mouse
  (`mouse_degrees` per unit), pitch held to `pitch_min`..`pitch_max`, or taken from a
  cameras-kit camera named by `look_from`. Interact: a ray of `reach` from the eye, along the
  look (first) or the facing tilted `tilt` down (third), to the first thing tagged
  `interact_tag`; events `character.focus` on a change and `character.interact`, and a
  message `interact` to it if it has a Script. Events also `character.jump`,
  `character.land {speed}`, `character.crouch {on}`.
- All state is `self.state.ch`; every number is a parameter with a tuned default
  (`DEFAULTS`). The eye and model children are found once, at the first tick.

## Why

- A script cannot change a character's collider: the engine builds the controller's shape
  once from `Collider` and rebuilds it only for live edits and asset reloads. The kit must not
  change the engine, and the crouch must hold under a ceiling, so the body is the smaller
  capsule and the standing part is kept by queries. The course proves it: both characters
  crouch under a 1.3 m gap and stay crouched after the key is let go until the head fits
  (ticks 381 and 376; the key went up at 332).
- The kit's own velocity (not the controller's instant speed) gives the walk and stop their
  feel and works the same with stick and keys; the controller keeps doing what it does well.
- The first-person eye is a child of the body, so the kit works alone, without the cameras
  kit; `look_from` and the locomotion kit's `drive(self)` after `step` join the other kits
  when a game has them (a new-project test: a knight with an orbit camera runs the course to
  the same place as the capsule, and its graph jumps and lands).

## Rejected

- Changing the engine so a script can resize the collider: kits do not change the engine,
  and no package owns that today. If one adds it, the head casts can go.
- Two bodies (standing and crouched) swapped on each crouch: two ids, two states and the
  controller's vertical speed to hand over each time; clone and destroy also loses the id.
- A head collider as a child: the kit's own queries hit it, and `exclude` takes one entity.
- Moving the body itself (`CharacterPlaced`) instead of through the controller: it would
  repeat steps, slopes, snap and platforms the engine already does.

## Consequences

- To other systems a standing character is only `crouch_height` tall: a ray or a trigger
  above that misses it. A lift carrying a standing character into a ceiling, or a step up
  under a low ceiling, is not guarded by the head casts.
- Entities run in id order, so a `look_from` camera needs a lower id than the character.
- A child added after the first tick is not seen (the ids are kept from then).
- Cost (100 characters, random input): about 15 ms p50 a tick, of which the engine's
  controllers alone are about 7 ms; see `kit.json`.
- No reference image yet: the build machine had no GPU or software Vulkan adapter.

## Focuses

- Modularity: one script, two prefabs and an input map; usable alone, joins the cameras and
  locomotion kits by a name and an import.
- Limited context: `kit.json` under 1.5 KB; the script's header says how to set it up.
- Performance: two shape queries and one ray a character a tick; children found once.
- Graphics: draws nothing of its own (the third-person model is the game's).

## Note 2026-12-11 (PHY-17)

Physics now changes a character's shape when its `Collider` changes (decision 0358), so the
crouch above is no longer built with head casts: the body is the standing capsule (`height`)
or the crouched one (`crouch_height`), the kit writes the collider and physics keeps the feet,
refuses standing up where the head does not fit (`character_shape_refused`, asked again each
tick) and lets a crouch always happen. The two shape casts and the overlap are gone; a
ceiling still stops a rise, judged from how far the feet rose against the vertical speed. To
other systems a standing character is now `height` tall. The course's stand-up is tick 376
for both characters (the key went up at 332); the cost line in `kit.json` was measured again
(17 ms p50 for 100 characters, the same as the old kit on the same machine within noise).
The sections above stay as they were decided.
