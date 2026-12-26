# 0794: STEP stages, materials and parts as pieces, with a hull per solid

Status: accepted (AST-19).

## Problem

A game that keeps its buildings as STEP files wants the same pieces a glTF gives (decision
0548): a stage lifted off, a wall broken, one material of a stage drawn as one mesh. Its
structure files (decision 0626) must name those pieces, and a convex hull around a whole
stage of planks is a solid block where the building is open.

## Decision

- `file.step#stage` and `file.step#stage/part` are nodes of the model's rig (decision 0791):
  a stage keeps its place, a part sits at its frame's origin, as glTF nodes do.
- `#stage.material`, where no node has the whole name and `stage` is a node, is the parts
  below `stage` whose last path segment is `material` or begins with `material.`, merged into
  one part in the stage's space (normals by the inverse transpose): one draw. Parts of
  another material index under that name are left out with a note. The rule is in
  `engine_assets::piece` and applies to any model whose nodes are named that way.
- `engine_assets::load_rig` answers a STEP file from its model (the model cache keeps it), so
  structure files list STEP stages and parts like glTF nodes.
- A structure piece of a STEP model keeps the run of points of each solid. The standing
  compound holds one convex hull per solid, and the piece's volume (its density when freed)
  is the sum of those hulls. glTF pieces keep one hull each, so their hashes do not move.
- A freed piece stays one convex hull of all its points (`ConvexHull` of its game mesh).

## Consequences

- A test building made for the purpose (`stages.step`, two stages, a part name in each)
  pins a state hash with its colliders, checked on the Linux and Windows test jobs.
- A model with no collider reaches no hash: swapping its STEP file leaves the hash as it was.

## Rejected

- A convex decomposition per piece: slower, approximate, and the solids are already convex
  or near it.
- Material pieces as their own syntax (`#stage@material`): the dotted name is how the parts
  are named in the file, so the piece name reads the same.
