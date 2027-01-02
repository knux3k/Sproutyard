# 0840: The part under a finger, and parts held off the body

Status: accepted (ANI-17).

## Problem

A game lets a player touch a body, take hold of a part, ease it out and put it back. It needs the
part under a ray or a fingertip as it is drawn, and a part that may be anywhere this frame.

## Decision

- `engine_anim::body_pick::body_part_at` (a ray) and `body_part_near` (a point) pose the parts a
  full character wears, a sphere per part first and then its triangles, and return the place,
  layer, variant, point and normal. The operation is `body_pick`, the script call
  `engine.bodyPick`. The part library is read at the first pick and kept.
- `EasedParts` holds at most 16 parts per character: how far out of the body, how far from there
  in the world, and how strongly its edges shine. The operation is `body_ease`, the script call
  `engine.bodyEase`. It is looks: never saved or hashed, read each frame, so a hand may move it
  every frame.
- The renderer leaves the held part out of the character's own parts, draws it as one more
  instance with the same palette moved by the offset, and draws the surface under it. It follows
  pose and shape.
- "Out" is the mean normal of the part's surface; for a sleeve, whose normals cancel, along the
  limb.
- Only full characters are picked and eased. Swap a copy first (0839).

## Consequences

- A pick poses thousands of vertices on the CPU, so a script pays 64 calls for one.
- A held part is picked where it is held, and the surface under it where it was.
- Seams are hard edges, so a ray exactly along one may pass between two swollen parts.
