# 0905: Opaque draws put their instances near to far; groups keep key order

Date: 2026-12-25. Status: accepted. On decisions 0108 (instance order by group), 0285 and
0710 (single-pass stereo), 0714 (backdrop groups last). Focus 3 (performance).

## Problem

Opaque and cut-out draws go out in group key order (model, part, material source, ...), and
the instances of a group in entity order. Nothing puts what is near before what is far, so
the lit shader can run for pixels that a later draw covers. The depth prepass runs only on
ray-traced frames. A headset at 2480x2480 a eye with MSAA 4 is limited by GPU time, so
shaded pixels that are thrown away matter there.

## Measured

Machine: the cloud container, 4 threads, llvmpipe (lavapipe, Vulkan, LLVM 20). Release build.
Lavapipe has no early-Z hardware, but it does test depth before shading in software, so it
skips hidden fragments as a card does; a card's ratio of shading to other work differs, so
its times say nothing about a card's gain.

Overdraw was counted with a temporary switch, not kept: the overdraw debug view's pass drew
every opaque draw again in the frame's own order with the depth test and depth writes on and
back faces culled, while the lit opaque draws were left out; each fragment that passed added
1/16 linear, and the image was read back. The mean over covered pixels is how often the lit
shader runs per pixel (1.0 is ideal). One view, MSAA 4, tick 2.

Scenes: a town (scatter-forest's terrain and forest enlarged to 200 m and 160 m, 240 copies of
`house.glb` with 21 parts, 400 boxes, cylinders and spheres of their own colours; 6378
instances in 37 draws, camera 9 m up, 90 degree view), and five examples. Orders: today
(key), groups by their nearest instance with instances near to far (`nearest`, the order
first proposed), groups by the mean depth of their instances with instances near to far
(`mean`), key order with instances near to far (`instances`, chosen).

| Scene (size) | key | nearest | mean | instances |
| --- | --- | --- | --- | --- |
| town (1440x1440) | 1.630 | 2.330 | 1.958 | 1.539 |
| scatter-forest (1024) | 1.781 | 1.349 | 1.361 | 1.712 |
| terrain-valley (1024) | 1.130 | 1.008 | 1.008 | 1.130 |
| fog-valley (1024) | 1.432 | 1.210 | 1.141 | 1.409 |
| grid-dungeon (1024) | 3.296 | 1.054 | 1.022 | 1.054 |
| vehicle-race (1024) | 1.302 | 1.107 | 1.107 | 1.108 |

The town with the depth test off: 7.94 layers. In the town, ordering groups by depth draws the
terrain tiles (one instance each, spread over every depth) and the forest's one cone draw
(1085 trees from near to far) before the houses, so everything behind the houses is shaded;
key order draws the houses first and the terrain (`mesh:terrain/...`) last by name. Ordering
groups by any one depth helps open scenes and hurts that one; ordering instances inside a group
was better or equal in every scene.

GPU time of `main (stereo)` (pass timer, `bench --eyes 2 --size 1440x1440 --msaa 4
--gpu-passes`, single-pass stereo, 30 frames after 5 of warm-up, two rounds alternating):

| Scene | key p50 (p10 to p90) | instances p50 (p10 to p90) |
| --- | --- | --- |
| town | 909 (849 to 947), 892 (854 to 980) ms | 903 (872 to 986), 925 (861 to 984) ms |
| grid-dungeon | 483 (445 to 508), 476 (431 to 585) ms | 424 (407 to 459), 427 (407 to 452) ms |

In the town the order makes no difference on lavapipe that the spread can show (`nearest` 949
and 937, back to front 918 and 929); in the dungeon, 3.3 shaded layers down to 1.05, the pass
is 11 % faster.

CPU cost of the sort (release, same machine, per frame, p50): 743 instances in 36 draws
0.025 ms (p90 0.030); 1472 instances 0.047 ms; the town's 6378 instances 0.22 ms; the
meadow's 18,274 bulk copies in view 0.62 ms. About 33 ns per instance in view.

## Decision

- After the instances are placed by group (0108), each opaque or cut-out draw's instances in
  view are sorted near to far by the depth of their bounding sphere's centre along the views'
  mean forward axis: for a stereo pair (one pass or two), the centre of the eyes. Equal depths
  keep frame order (the instance's name, which grows in frame order, is the low half of the
  sort key), so the order is the same on every run.
- Groups keep key order, backdrop groups last (0714). Draw calls, their ranges, batching and
  instancing are unchanged; only which instance sits where inside a draw's range moves. Shadow
  map bits move with their instance, so each cascade draws the same casters.
- Not sorted: see-through draws and blended game shaders (their own sort and its ties read
  frame order), shadow-only instances, and a draw with more than 4096 instances in view
  (`NEAR_FIRST_MAX`: a meadow's grass draws would cost milliseconds).
- Pictures change only where two surfaces have the same depth: in the town at 720x720, 3
  pixels by at most 10 of 255, at overlapping roofs.

## Rejected

- Groups ordered by their nearest instance (the first proposal): 43 % more shaded pixels in
  the town. By the mean depth: 20 % more there. A group that spans the whole view has no one
  depth; splitting groups by distance would split instanced draws.
- A depth prepass on every frame: it draws every vertex twice and is not measured here.

## Later

Measure the pass on a headset's own GPU; if group order still costs there, a heuristic that
puts large occluders first (and ground last) needs a scene set with towns and open land.

## Review: pieces on one plane (same day)

A review asked what happens to instances of one draw whose surfaces coincide. The depth test
is `LessEqual`, so at equal depth the last drawn wins: frame order picked the same piece in
every frame; near to far lets the camera pick.

Measured with `tests/coplanar_order.rs` (GPU): four overlapping floor tiles, a quad on a
wall and a box flush inside another, each with its own `Tint`, 40 camera steps. Frame order:
the winner of an overlap never swaps. Near to far as decided above: it swaps in 30 of the 40
frames, and every frame differs from frame order (up to 2706 pixels at 256x192). Pieces that
only touch tie too: in grid-dungeon, near to far changed 79 pixels (up to 48 of 255) along
the edges where a block's side meets the next floor tile's top.

Changed:

- Two instances whose world boxes meet, touching included, each grown by four steps of the
  depth buffer at its far side, keep frame order between them; the rest stays near to far as
  far as those pairs allow (`renderer/near_first.rs`: boxes on a grid as coarse as the
  largest, 13 neighbour cells each, then Kahn's order taking the nearest ready instance). A
  draw that needs more than 32 box tests per instance keeps frame order. Fragments can only
  have equal depth where two surfaces share a point, so the pictures are frame order's: the
  test above gives 0 swaps and 0 changed pixels, and the six scenes below match frame order
  byte for byte.
- That leaves little: lit layers per pixel (same method as above) key / first sort / now:
  town 1.630 / 1.539 / 1.603, scatter-forest 1.781 / 1.712 / 1.720, grid-dungeon 3.296 /
  1.054 / 3.127, vehicle-race 1.302 / 1.108 / 1.302, fog-valley 1.432 / 1.409 / 1.409,
  terrain-valley 1.130 / 1.130 / 1.130. Kit pieces and touching props chain every instance
  to its neighbours. `main (stereo)` p50, one round (1440x1440 a eye, MSAA 4, lavapipe):
  grid-dungeon 481 ms off, 436 first sort, 468 now; town 906, 912, 909. CPU per frame, p50:
  grid-dungeon 0.05 ms first sort, 0.94 ms now; town 0.23 and 2.4 ms.
- So the sort is a setting, off by default: `Renderer::set_near_first` (and `Offscreen`'s),
  or `SPROUTYARD_NEAR_FIRST=1`. On, it never changes a pixel; it is there for scenes of
  free-standing instances and for a headset measurement.

Rejected: depth quantised to a coarse step (an instance on a step's border still swaps with
its neighbour); the first sort as an option (it trades pixels that change with the camera for
speed).
