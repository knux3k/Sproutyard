# 0422: No disk cache of compiled pipelines; the driver's cache is enough

Date: 2026-12-16. Status: accepted. Focuses 3 (performance), 1 (modularity).
Roadmap package FRM-2, its pending part "disk cache" (decision 0412).

## Context

Decision 0412 left one part of FRM-2 open: a cache of compiled pipelines on disk, so a
second start of a game skips the driver's compiles. wgpu makes one only through
`Device::create_pipeline_cache`, an `unsafe fn`: the caller promises that the bytes it
passes came from `PipelineCache::get_data` on a matching adapter, which a file on disk
cannot prove. It is not a C call, and CODE-RULES.md rule 1 allows `unsafe` only for C calls,
each reviewed by the owner. The part waited for a hardware measurement and that review.

## Measurements

- Software renderer (Mesa lavapipe, Vulkan, Linux cloud container), the showcase scene,
  26 pipelines, first frame from process start, three runs each, 2026-12-16: no cache
  2.0 to 2.8 s; wgpu's cache alone 2.0 to 2.2 s (the driver gives it 96 bytes, a header:
  nothing is kept); the driver's own shader cache alone 0.85 to 0.87 s on later starts;
  both 0.88 s. Same result as 0412's five-scene run (6.3, 5.8, 1.9 s).
- Desktop GPU, Vulkan (OWN-1, 2026-12-06, proofs/hardware-gpu.md): the driver's own cache
  already takes the render modes' first frames from 8.7 s to 1.6-1.7 s; most of what is
  left is the proof games' loading, which a pipeline cache does not touch.
- wgpu 30 has the feature (`PIPELINE_CACHE`) on Vulkan only: DirectX 12, Metal and the web
  ignore it, so on Windows it would do nothing.

## Options

1. Build the disk cache behind one reviewed `unsafe` block (open the file, check the
   adapter key, fall back on bad bytes). Gains nothing measurable where it runs, nothing
   at all on DirectX 12, and adds a rule exception, a file format to version and a cache
   to bound and clear (MEMORY-AND-CRASHES.md).
2. Leave it out and rely on the driver's own shader cache, which every desktop and Mesa
   driver keeps per user and keeps bounded.

## Decision

Option 2. FRM-2 has no pending part left; no `unsafe` is asked for.

`PipelineMaker` stays the one place pipelines are made (0412), so a cache can still be
added there in one file if a later measurement shows a gain: a Vulkan driver without its
own cache (some phone drivers, PLT-3) is the case to measure first.

## Consequences

- A game's second start is as fast as the driver's cache makes it; the first start after
  a driver or game update compiles every pipeline once, as before.
- Nothing changes in code, hashes or images.
