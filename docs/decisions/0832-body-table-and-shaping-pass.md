# 0832: The body table and the shaping pass

Status: accepted (ANI-13).

## Problem

Thousands of different bodies must cost about what identical copies cost, never touch the
state hash, and reach the GPU without a draw per copy.

## Decision

- Resource `BodyTable` (`engine_core::spatial`): body 1 to 65,535, each a `Body` of a set
  mask, 32 channel bytes and a stance (`u16`, 0 all legs carry to 1 only the back pair; the
  record carries it now, ANI-16 and ANI-17 read it). Body 0 is none. Shared behind an `Arc`
  with a version, so the frame takes it without a copy and the GPU gets it again only when it
  changed. It is presentation: never saved, never hashed. Place variants and the place mask
  join the record with ANI-14.
- `CrowdCopy.body` names a body (0 none). Navigation rows get theirs from `set_row_body`, the
  `body` field of `crowd_look`, or script `engine.crowdBody(crowd, row, body)`; a row's body
  is runtime only, like its look, and a game sets it again after a load. Operation `body_set`
  and script `engine.bodySet(index, bytes, stance)` fill the table; `body_set` also takes
  values by channel name and converts them with the bake's ranges. No separate `crowd_body`
  operation: `crowd_look` carries the field, which keeps the listing short.
- A compute pass (`body.wgsl`, before any crowd draw) runs one thread per near, mid or
  far-mesh copy that names a body: it blends the frames the copy plays from the local image,
  applies the channels, multiplies down the nodes and writes one palette entry (three matrix
  rows and the swell, 64 bytes) per pose image slot. The vertex stage reads the copy's
  palette entries instead of the shared pose image when the copy's look lane 3 is not 0.
- On mesh instances look lane 3 carries the copy's first palette entry plus one, not the body
  index: the vertex stage needs the entry, and the body index is the compute pass's input.
  Cards keep lane 3 as decision 0824 says; shaped cards wait for ANI-18, so a far card shows
  the bake's own shape.
- The palette is one 8 MiB buffer, made with the first body bake: 131,072 entries, 2,048
  copies of a 64-slot body a frame. Copies past it draw with the bake's own shape and are
  counted (`unshaped`). One small uniform and bind group per crowd per frame; one dispatch
  per crowd.

## Consequences

The instance stays 76 bytes. Copies with `body` 0, and every crowd without a body bake, skip
the pass and draw exactly as before. A test draws 100 knights with 100 different bodies in
the draws and instances of 100 identical ones; 100 neutral bodies differ from no bodies in
0.03 % of pixels (float rounding of the palette path).
