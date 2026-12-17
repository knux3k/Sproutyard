# 0768: Bulk draw copies are measured on the job threads

Date: 2026-12-17. Status: accepted. Amends decision 0300. Focuses 3 (performance), 4 (graphics).

## Context

The `scatter-meadow-render` frame was over its 11.1 ms budget at p99 and bound by the CPU:
recording took 8.5 ms, the GPU under 1 ms. Mesh draws were prepared on rayon's pool (0300) but
bulk draws were not: 58,348 grass, shrub and stone copies were placed, culled, given a level
of detail and shadow maps on one thread.

## Decision

- Each bulk draw part's copies are measured on the pool into a list kept between frames (one
  per part this frame), then grouped on the calling thread in frame order as before, so the
  instance buffer, group order and stats are unchanged.
- Under 2,048 copies a frame the work stays on the calling thread (waking the pool costs more).

## Consequences

- Meadow recording 8.5 -> 5.9 ms; frame p99 11.0 to 11.2 -> 8.7 to 9.4 ms. Reference images
  unchanged.
- Each copy's instance data is written twice (list, then the frame's array); the lists hold
  memory for this frame's parts only.
