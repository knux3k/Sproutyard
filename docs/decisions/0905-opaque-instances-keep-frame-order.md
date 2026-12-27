# 0905: Opaque instances keep frame order; near to far was measured and dropped

Date: 2026-12-27. Status: accepted. On decisions 0108 (instance order by group), 0285 and
0710 (single-pass stereo), 0714 (backdrop groups last). Focus 3 (performance).

## Question

Opaque and cut-out draws go out in group key order, and the instances of a group in entity
order. Nothing puts what is near before what is far, so the lit shader can run for pixels a
later draw covers. Would sorting near to far save that?

## Measured

A cloud container with a software graphics card (lavapipe), release build. Lit layers per
covered pixel (1.0 is ideal), counted with a temporary additive pass, one view, MSAA 4. Orders:
today's (key); groups by their nearest instance or mean depth, instances near to far; key order
with instances near to far (`instances`).

| Scene | key | nearest | mean | instances |
| --- | --- | --- | --- | --- |
| town, 6378 instances | 1.630 | 2.330 | 1.958 | 1.539 |
| scatter-forest | 1.781 | 1.349 | 1.361 | 1.712 |
| terrain-valley | 1.130 | 1.008 | 1.008 | 1.130 |
| fog-valley | 1.432 | 1.210 | 1.141 | 1.409 |
| grid-dungeon | 3.296 | 1.054 | 1.022 | 1.054 |
| vehicle-race | 1.302 | 1.107 | 1.107 | 1.108 |

- Ordering groups by one depth hurts the town: its terrain and forest each span the whole view.
- `instances` made grid-dungeon's main pass 11 % faster (about 480 to 426 ms) and the town's no
  faster. The sort cost 0.025 ms for 743 instances and 0.22 ms for 6378.

## Why it was dropped

The depth test is `LessEqual`, so where two surfaces share a plane the draw order picks which
one shows. Frame order picks the same one in every frame; near to far lets the camera pick.
Over 40 camera steps past overlapping floor tiles, a quad on a wall and flush boxes, the winner
swapped in 30 frames: visible flicker.

Kept exact (instances whose boxes meet stay in frame order), the pictures matched frame order
byte for byte, but kit pieces and touching props chain every instance to its neighbours, and
the gain went: grid-dungeon 3.127 layers instead of 1.054 and a pass no faster, the town 1.603,
with a sort of 0.94 and 2.4 ms of CPU a frame.

## Decision

Opaque instances keep frame order inside a draw, and groups keep key order. Nothing was built.
`crates/engine-render/tests/coplanar_order.rs` holds the property that ruled the sort out: with
frame order, the winner of a shared plane never swaps as the camera moves. A later change to the
draw order has to keep it green.

Also rejected: depth quantised to coarse steps (an instance on a step's border still swaps with
its neighbour). Not measured: a depth prepass on every frame, and any of this on a hardware card.
