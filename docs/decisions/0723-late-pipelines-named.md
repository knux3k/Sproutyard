# 0723: Late pipelines are named

Status: accepted

## Problem

`Renderer::late_pipelines` (decision 0412) counts pipelines made after warm-up but does not say
which they were. A game measured one late pipeline on one machine and not on another, and
could not tell which pipeline it was.

## Decision

- `PipelineMaker` names each pipeline made while the renderer marks pipelines as late. That is
  after the first frame and outside `Renderer::warm_up`, which is the same rule as the count.
  A name is the label, the sample count, the colour and depth formats, and the view mask of a
  stereo pipeline.
- It keeps the first 32 names (bounded, per the memory rules). The count goes on past them.
- `Renderer::late_pipeline_names` and the offscreen `late_pipeline_names` return them in the
  order they were made.
- The `warm_up` test checks that a shader stored in play gives one name per late pipeline.

## Consequences

A run that reports late pipelines can now say which ones, so a warm-up gap can be traced
without adding debug prints to the engine.
