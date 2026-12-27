# Levels: blockout and placement

Build a level in a few calls instead of one `entity_create` per box. All four work on a scene
file or a live `session`; the three edits take `dry_run` (check and report, change nothing).
Answers are short on purpose: counts, ids and bounds, never one row per entity.

- `blockout_add`: `kind` is Box, Ramp, Stairs, Cylinder or Wall. `position` is the
  middle of the bottom face, `size` is [x width, y height, z depth] in metres, so a floor at
  height 0 is `position [0, -1, 0]`, `size [40, 1, 40]`. It adds Transform, Model,
  Material and a fixed Collider. A ramp rises toward +Z (`yaw_degrees` turns it), stairs
  are solid steps (`steps`), a wall runs to `to` [x, z]. Answer: `first_id`, `last_id`, `bounds`.
- `entity_array`: copy `id` with `pattern` Line (offset, count), Grid (counts, spacing) or
  Circle (centre, radius, count). Build one tile or pillar, then array it.
- `entity_align`: `ids` and a `mode`: Ground drops each onto the fixed collider below
  (unplaced ones are listed, not moved), Grid snaps to a cell, Spread puts them evenly
  between two points.
- `scene_measure`: Entity, Scene, Distance (centres and gap) or Near a point with a
  radius, nearest first, paged with `offset`. Use it instead of a screenshot to check that a
  room fits or two things touch. Boxes are axis-aligned and come from the collider or a
  built-in shape; a glTF model counts as a point.

Going from one level to the next: a script sets the `SceneChange` resource. A window then
loads the next scene off the frame, runs no tick until its models, meshes, textures and
pipelines are on the GPU (a few milliseconds of uploads a frame, 0919), and shows
the asking scene's `LoadingCard` resource meanwhile (`background`, `image` or "", `bar`,
`tips`). Give a scene with large models a card; the ticks are the same with or without one.

## A level or kit from a modelling tool (glTF)

- One piece of a file: `Model.asset` `kit.glb#Wall` draws node Wall and what hangs below
  it, centred on the entity; `kit.glb#Wall#only` leaves its children out; `#@3` is node 3.
  Pieces work as collider models too. They do not animate.
- A whole level: `gltf_instantiate` with `scene` and `file` (relative to the scene's folder).
  One entity per node under a new root, placed with `ChildOf`; lights and cameras come from
  the file (point and spot: candela / 25; sun: lux as is; `light_scale` to adjust). It
  writes a prefab beside the file and places a copy at `at`; `entities: true` places plain
  entities instead. After the file changes, call it again: the copy is synced and keeps
  what you changed on it.
- Colliders, from node extras `{"collider": "box"|"convex"|"mesh"|"sensor"|"none",
  "draw": false}` or the name's ending (`-` or `_` before it): `col` mesh, `colonly` hidden
  mesh, `convcol`/`convcolonly` convex, `boxcol`/`boxcolonly` box, `sensor` hidden trigger;
  prefixes `UBX_`, `UCX_` hidden box, convex. Each gets a fixed body.
