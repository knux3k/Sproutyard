# 0831: Shape channels in a crowd bake

Status: accepted (ANI-13).

## Problem

One crowd bake shows one body: copies differ only in a uniform scale. A game wants each copy
of a bake to have its own limb lengths, girths, head size, padding and resting angles, for
thousands of copies, from a short list of numbers, in the draws of identical copies, without
a vertex hook of its own (decision 0830).

## Decision

- `anim_bake_crowd` takes `channels`; with any, the bake file gets a body section after the
  pose image (tag `BODY`, read only when present, so older bakes and readers are unchanged).
  The section holds the body nodes (the skin's joints that carry a pose image slot, the listed
  bones and their ancestors, parents first, at most 64), each node's own axis (towards its
  children's rest offsets, else its own offset, else +Y), each slot's node and inverse bind, a
  local pose image (rotation, translation, scale per node per frame, sampled like the pose
  image) and the channels. The channels go on the operation, not a `*.body.json` file next
  to the model: a bake is already made by one call, and the operation lists each channel's
  byte meaning back.
- At most 32 channels, each named, listing bones (at most 8 channels on one bone), a kind, a
  range and, for some kinds, an axis or a depth. Kinds: `length` along the bone's own axis
  (its vertices and its children's offsets, not their scale); `girth` across that axis, both
  cross axes or one given axis, moving the children's offsets but not their scale; `size`
  uniform, passed down; `swell` along the vertex normals by the value times `depth` metres
  (default 0.01); `turn` about a given axis in the bone's space, degrees, after every clip
  sample.
- A channel is a byte. The byte for the neutral value (1, or 0 for `swell` and `turn`) is
  exact; each side of it maps geometrically for the scale kinds (every step the same share)
  and linearly for `swell` and `turn`. A range that does not hold the neutral value maps
  plainly from end to end. `engine_assets::body::ShapeChannel::byte` and `value` convert.
- The engine shapes nothing it was not told to: a channel bit left clear is the neutral value,
  so a body record of zeros is the bake's own shape.
- Morph weights are not built. The five kinds cover the limb, girth and head ranges the plan
  names; a shape bones cannot make (a snout, a brow) is a separate part (ANI-14), which costs
  no per-copy vertex data. Built only if a game shows a shape neither can give.
- Joints blend by the skin's weights between shaped bones, so there is no gap at a joint by
  construction; normals use the cofactor of the shaped matrix, so girth and length shade
  right. A largest normal jump across a joint is not yet measured: it follows with the
  reference images at the channels' ends.

## Consequences

The bake grows by about 48 bytes per node per frame (the local image) on disk; the renderer
keeps only the packed tables (the local image is dropped from memory after upload). The same
CPU function (`engine_assets::body::pose`) gives a shaped pose for picking and a full
character later (ANI-17), and a GPU test holds the shaping pass to it within 0.0001.
