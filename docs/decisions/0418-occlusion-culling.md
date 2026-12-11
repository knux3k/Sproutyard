# 0418: Occlusion culling with a conservative CPU depth image

Date: 2026-12-11. Status: accepted. Focuses 3 (performance), 2 (limited context), 1
(modularity). Roadmap package FRM-6.

## Context

Frustum culling and level of detail (decision 0080) draw everything inside a view, even behind
walls. Indoors and in towns most of what is in front of the camera is hidden, and every hidden
instance still costs recording on the CPU and vertex and fragment work on the GPU. The engine
promises that culling never changes a pixel: reference images and the frustum test prove it.

## Options

1. Occlusion queries on the GPU, last frame's results this frame: no CPU raster, but a frame
   late (things pop in when the camera turns) and a read-back the window loop waits on.
2. A depth pyramid from last frame's GPU depth, tested on the GPU (two-phase culling): needs
   GPU-side draw lists the backends here do not all have (FRM-5 found indirect draws limited).
3. Large occluders drawn into a small depth image on the CPU each frame, boxes tested against
   it while instances are grouped. Same frame, no read-back, works on every backend.

## Decision

Option 3, opt-in through the resource `OcclusionCulling { resolution, min_size, max_occluders }`
(`crates/engine-render/src/occlusion.rs`, used by `cull.rs` and `renderer/opaque.rs`).

- Conservative in the only direction that matters: an image pixel takes an occluder's depth
  only when the occluder covers the whole pixel square (all four corners inside, inset by a
  thousandth of a pixel), and then its farthest depth over the square. Depth is affine across
  a planar polygon on screen, so that is a corner's depth.
- A part's triangles are merged into convex coplanar polygons when the model loads (a box face
  is one quad, a subdivided floor a few rectangles): otherwise each quad's diagonal would leave a
  row of pixels that no single triangle covers. Parts over 512 triangles never occlude.
- An instance is hidden when the nearest depth of its part box (eight corners, new
  `GpuPart::extent`), projected and widened by one pixel, is farther than every texel it
  touches plus `1e-6`; a max pyramid keeps the test to at most 16 texels. Boxes, not spheres:
  a sphere round a 10 m wall is a 10 m cube that nothing hides.
- Each view has its own image; an instance leaves the views only when every view's image hides
  it, and then is `ShadowOnly` or `Hidden` exactly as if it were outside them.
- The largest `max_occluders` candidates on screen are drawn, ties in frame order, so the same
  frame always culls the same way. No state: nothing is kept between frames, so there is
  nothing to rebuild after a device loss.

## Consequences

- Building interior (3 x 3 rooms with doorways, 185 instances, 26 recorded camera frames):
  every frame pixel-equal with and without, at most 30.8% of instances drawn (frustum culling
  alone: up to 52%). Cloud machine, software GPU: the culling work is 0.09 ms a frame (41
  occluders, 185 box tests), the frame falls from 12.3 to 9.8 ms at 320x180 and 57.2 to
  52.5 ms at 1280x720 (medians). Hardware numbers wait for an owner session.
- Presentation only: `state_hash` is the same with the resource and without it.
- `RenderStats.occluded` and `observe_frame`'s `instances_occluded` (left out when 0) count
  what it hid; `instances + culled` is still every static instance.
