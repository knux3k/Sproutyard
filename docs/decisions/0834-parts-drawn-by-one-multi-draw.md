# 0834: Bodies of many parts drawn in one multi-draw

Status: accepted (ANI-14, second part). Reduced mid parts came with 0835 and groups, cuts and
worn layers with 0847; the plan's GPU-written part instances are not built yet (see the cost
table in 0835: the CPU-written instances cost about 42 ns each).

## Problem

Five hundred bodies of two hundred parts each would be 100,000 part copies; a draw per part
or per variant would be thousands of draws a frame.

## Decision

- Component `CrowdParts { library }` beside a `CrowdDraw` whose bake has a body: its near and
  mid copies draw as the parts of the library (`anim_bake_parts`, decision 0833) instead of the
  bake's model. Far copies (far mesh or cards) keep the model.
- Each body names a variant byte per place in the body table (`BodyTable::set_parts`,
  operation `body_set` field `parts`, script `engine.bodyParts(index, bytes)`): 0 is the
  place's own piece of the body surface, `k` its `k`-th variant in name order, a byte past the
  variants the surface. A body with no bytes draws the whole surface. Never hashed or saved.
- The renderer joins every mesh of a library (per place its surface piece, then its variants)
  into one vertex, skin and index buffer, so every mesh draws from the same bindings. Each
  frame it pairs each near or mid copy with the mesh of each of its places, sorts the pairs by
  mesh with a counting sort (copy order kept within a mesh, so the image is the same every
  run), appends one instance per pair and writes one indexed indirect argument per mesh with
  instances. Each level then draws with one `multi_draw_indexed_indirect`. On a device that
  cannot draw indirect instances from a first instance past zero, the same arguments are
  drawn one by one, and the image is the same.
- A part instance is, for now, a copy of its copy's 76-byte crowd instance, written by the
  CPU. That keeps one vertex path for copies and parts (shape palette, pose image, looks) and
  costs about 1 MB a frame for 15,000 parts. GPU-written 8-byte part instances, as the plan
  has them, come when a measured scene needs them.
- One material for every part: the bake model's first. A library atlas and up to four
  material slots (0846) come with it later.
- Mid copies draw the full parts; reduced parts with locked edges (0835) come later.

## Consequences

A crowd with a library draws its near copies in one draw and its mid copies in one more,
whatever the parts; shadows the same. A test draws 30 bodies, each with its own top part and
girth, in the draws of 30 copies of the plain model, and the surface pieces alone give the
model's image exactly.
