# 0447: View scale, and how cells would sit on a round world

Date: 2026-12-10. Status: accepted (view scale built; round worlds designed, not built).
Package WLD-12 (cells far out: decision 0379). Focuses 1 (modularity), 3 (performance),
4 (graphics).

## Context

Games with large simulated worlds show one world from hand height and from far above, and a
headset player may be a giant over a map or an ant on a table. Everything that measures
distance for the player (pointer rays, grab reach, sound, eye distance, the depth range)
must follow that size, or a giant's hand ray stops at 10 m and a city whispers. The package
also asked how tiles and cells would sit on a sphere, built only if the owner asks.

## Decision

- **`ViewScale { scale }`** (core component, default 1; not finite or not above 0 reads as
  1) on a camera, a headset rig or any of their parents (the nearest one up the `ChildOf`
  chain counts, at most 64 links). It is scene data and in the state hash.
- **What it scales.** Camera near and far planes (both, so depth precision is the same at
  every scale); hand and pointer ray range and grab reach (INP-6), from the hand's source
  (camera or tracked hand); the listener's hearing (distances divided by the scale, so a
  giant hears a whole city at the loudness a person hears a room); the headset's play space
  (eye distance and tracked hands scaled about the rig; tracked entities take the rig's
  scale and cell). Physics, navigation and the simulation never read it: the world is the
  same size for everyone, only the viewer changes.
- **Cost.** Without the component id nothing is looked up. With it, one chain walk per
  camera, hand source and listener per tick.
- **Round worlds (design only).** A sphere is six cube faces projected out (a cube sphere,
  as planet tiles already are). A place would be `(face, cell x, cell z, offset)` with the
  face's own flat cell grid and `y` along the face normal, so every rule of decision 0379
  (exact moves, groups, view-relative drawing) holds within a face. Crossing a face edge
  maps the cell and rotates the offset by the fixed 90 degree turn between the faces (exact
  for whole cells). Gravity, up and terrain tiles follow the face. This is built only when
  the owner asks; until then round worlds stay the point-gravity scenes of the round worlds
  skill, which do not need cells below about 8 km radius.

## Consequences

- One scene at scale 1 and at scale 10,000 draws with the same near-to-far ratio (test
  `far_origin`, two reference images).
- A headset run at a scale other than 1 is not yet checked on a real headset.
