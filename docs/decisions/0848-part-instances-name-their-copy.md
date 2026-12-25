# 0848: A part instance is the 4-byte index of its copy

Status: accepted (ANI-14, fourth part). Replaces the 76-byte part instance of 0834.

## Problem

0834 wrote every part instance as a whole copy of its copy's 76-byte crowd instance. The cost
table in 0835 showed that copy as the cost that grew with parts: about 42 ns and 76 bytes
per part instance, so 1,000 near bodies of 200 parts cost 9 ms of render CPU. The plan asked
for 8-byte part instances written on the GPU.

## Decision

- A part instance is one `u32`: the index of its copy in the frame's crowd instances. The CPU
  still picks each body's meshes and sorts the pairs by mesh in copy order (the counting sort
  of 0834), then writes the sorted copy indices, 4 bytes each, to their own vertex buffer.
- The parts pipelines (`vs_part`, `vs_part_shadow` in `crowd.wgsl`) read the copy at that
  index from the crowd instances, bound as a read-only storage buffer at group 3 binding 5,
  decode it as the vertex stage would (tint as 8-bit unorm, up as 16-bit snorm) and run the
  same vertex code as a whole copy. The crowd instances buffer gains the `STORAGE` use.
- Only the parts pipelines have that binding, in a layout of their own; plain crowd draws,
  their group and their pipelines are unchanged. A library's group is made in `prepare` and
  made again when the crowd instances move to a larger buffer.
- No pass on the GPU sorts or writes the indices. A GPU sort that keeps copy order needs a
  count, a prefix sum and an ordered scatter per frame (atomics alone change the order from
  run to run, and so the image); with the copy bytes off the CPU the sort is about 10 ns per
  part, so it waits for a measured scene that needs it.

## Consequences

Part instances take 4 bytes instead of 76 (19 times fewer), with no change to any image: the
GPU tests in `crates/engine-agent/tests/body_parts.rs` give a pixel difference of 0 against
whole models, as before. Cost, from `part_cost_table` (release build, 1,000 bodies, render
CPU of both eyes, 4 cloud cores with the software renderer; the plain model cost 0.51 ms in
this run and 0.42 ms in the 0835 run):

| parts per body | near before | near now | mid now | far now | bytes sent (near, now) |
|---|---|---|---|---|---|
| 25 | 1.81 ms | 0.92 ms | 0.97 ms | 0.61 ms | 172 KB |
| 50 | 2.59 ms | 1.11 ms | 1.14 ms | 0.60 ms | 270 KB |
| 100 | 4.26 ms | 1.64 ms | 1.64 ms | 0.68 ms | 465 KB |
| 200 | 9.04 ms | 2.56 ms | 2.58 ms | 0.73 ms | 856 KB |
| 400 | 16.9 ms | 4.97 ms | 5.15 ms | 0.64 ms | 1.6 MB |

Each part now costs about 11 ns of render CPU (meshes chosen, sorted, written). 500 near
bodies of 50 parts cost about 0.3 ms over plain copies. GPU time was not measured (software
renderer). The vertex stage now reads the copy's 76 bytes from storage per part vertex instead of as
instance attributes; what that costs on real GPUs is not measured yet.
