# 0839: A full character is one more near copy of its crowd, with a pose of its own

Status: accepted (ANI-17).

## Problem

Near the player a crowd copy becomes an entity with an `Animator`, reaches and feet of its own.
It must keep the copy's shape, parts, colours, stance and stride, or the change shows.

## Decision

- `BodyCharacter` beside the `Model` names the crowd it belongs to, and holds its shape (channel
  values), stance, looks and the table body whose parts it wears. It is saved and hashed: the
  shape moves the legs, and the body table is looks.
- The bones take the shape before clips, gait and reaches run, so those work on the body as it
  is drawn. The renderer puts the pose into the crowd's palette as one more near copy: same
  parts, same shader, same draws.
- The swap is one call: `engine_anim::body::character_of(bake, copy, crowd, body, seconds)` gives
  the components (`BodyCharacter`, the state of the gait, legs, release), and `swap_layers` the
  clips. Copy and character share the ankle rule, scale, stride law and footfall order, so the
  character goes on in the middle of a step.
- `AnimGait` reads the character's stance. A clip made at stances (`name@0`, `name@1`, all of one
  length) is blended by it, as on a copy.
- `AnimGaitRelease` gives a clip the whole body, or one pair of legs, by a share from 0 to 1.
- An `AnimGait` on a scaled entity now steps by its drawn size. Before, a scaled model took the
  strides of an unscaled one and slid.

## Consequences

- Largest distance of any vertex from the copy's (cloud test, nine bodies, legs 0.5 to 2 times,
  stance 0 to 1): 0.14 mm at the swap, 1.3 mm in the 46 ticks after. With pegs or missing legs
  (0846): 0.09 mm and 0.90 mm.
- Pictures of five bodies, copy against character one tick after the swap: at most 4 of 147,456
  pixels differ by more than 24 of 255.
- On bodies at the ends of their channels a reach lands within 0.01 mm, a look within 0.001 degrees.
- 100 full characters, stepping, each with a reach and a look (4 cloud cores, release build):
  2.63 ms a tick, 0.17 ms of it over the same knights as plain models. Render CPU for both eyes
  1.20 ms, as the plain models. GPU time on hardware is not measured.
- A character whose crowd has no body bake draws as a plain model.
