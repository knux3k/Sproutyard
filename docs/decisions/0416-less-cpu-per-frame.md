# 0416: Less CPU per frame: instance upload beside recording, fewer repeated lookups

Date: 2026-12-11. Status: accepted. Focuses 3 (performance), 2 (limited context), 1
(modularity). Roadmap package FRM-5.

## Context

After the optimisation pass (decisions 0300 to 0304) a frame of the realistic benchmark
scene (decision 0284) is bound by CPU work on the main thread: simulation, extraction,
culling and grouping instances, writing them to the GPU, and wgpu turning the recorded
passes into GPU commands. A profile of the cloud machine (4 cores, software GPU, `perf` with
call graphs) put the main thread's recording at: grouping 1.7 ms, instance upload 1.1 ms,
wgpu's `finish` 1.3 ms, the rest small. The upload is a gather: each instance's 112 bytes are
read from the chunk that made it, in buffer order, so the reads jump around about 4.5 MB.

## Options

1. Keep instance data on the GPU for entities that did not move, updated by chunk.
2. Fill the upload on several threads, and while the passes are recorded.
3. Cut work that repeats per draw or per tick without changing its result.

## Decision

Options 2 and 3. Option 1 waits: in the benchmark scene 88% of instances move every tick,
so it would save little there, and it changes how every pipeline (game shaders included)
reads instances.

- The instance upload goes through upload memory the renderer keeps (`renderer/staging.rs`,
  at most four buffers, a too-small one is dropped): the copy into the instance buffer is
  recorded first in the frame's encoder, the mapped memory is split into stretches of 4,096
  instances, and the thread pool fills them while the main thread records the passes; the
  memory is unmapped before the frame is submitted and mapped again once the GPU has read
  it. The passes need only where instances go, not their bytes. Same bytes in the buffer.
- Grouping: what part `p` of a draw worked out (material, look, group) is kept per chunk and
  reused while the model, `Material` and `Tint` repeat, which skips the group map for most
  instances; the shadow map copies find each draw's casters for all maps in one sweep.
- Draws of one model share one name allocation per frame: the model cache lookups in
  `prepare`, the used-model marks and the skinned-draw pass skip a name equal (by address) to
  the last one; the skinned pass also skips models without deforming parts.
- The `follow` system keeps its target map from tick to tick (only looked up, never walked,
  so its order cannot reach the state); tweens clone the component table only when an entity
  has tweens.

Tried and dropped, by measurement: sorting extracted draws by key and moving each once (the
draws are nearly in order already, and the standard sort is faster on them), and reusing the
last asset name in extraction (no gain).

## Consequences

- On the cloud machine the benchmark's CPU time per frame falls 18% (5.51 to 4.50 ms;
  recording 4.39 to 3.43 ms; `proofs/performance.md`, FRM-5); every reference image and the
  drift hash are unchanged.
- The 30% of the package is not reached there; see decision 0417 and the open question under
  FRM-5.
- A renderer caller that records two frames into one encoder now gets each frame's instance
  data in order (the copy is in the encoder); before, the queue wrote both before either
  frame ran.
