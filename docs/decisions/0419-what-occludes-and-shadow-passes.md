# 0419: What may occlude, and shadow maps left out of occlusion culling

Date: 2026-12-11. Status: accepted. Focuses 3 (performance), 1 (modularity). Roadmap package
FRM-6.

## Context

An occluder on the CPU must be exactly what the GPU draws there, or something behind it that
should show is dropped. Several features change what is drawn from what a part's triangles say.
The package also asks for occlusion in shadow passes "where it is safe".

## Options

For occluders: (a) every opaque part; (b) only parts whose drawn surface is their triangles.
For shadow maps: (c) occlusion images from the light; (d) leave shadow maps to the frustum and
receiver tests (decisions 0102, 0109).

## Decision

(b) and (d).

- An occluder is a static part (not skinned or morphed) with its own opaque material or an
  opaque override: no blending, no cut-out (holes), no `Tint` below alpha 1, no game shader
  (it may move vertices or discard), no entity surface, no `SeeThrough`, default render
  layers, drawn at full detail (a reduced level is another surface), inside a view and at least
  `min_size` of the screen. Single-sided parts occlude only with faces the GPU keeps.
  Instanced bulk draws are tested but never occlude. A view whose camera does not see the
  default layer gets an empty image.
- Shadow maps are not occlusion culled: an instance hidden from the camera can throw a shadow
  the camera sees, so an occluded instance keeps its shadow-map draws (the test checks
  `shadow_instances` is unchanged). A light-view image would need its own proof that a
  hidden caster's shadow lands nowhere a pixel reads; the receiver test already drops most of
  those casters.
- Ray-traced frames (decision 0093) and culling turned off use no images.

## Consequences

Scenes built from boxes, walls and floors gain most; scenes of dense imported models gain
little until a model brings its own simple occluder mesh (not built; a later package can add a
`occluder` mesh part). Camera images and probes render with their own views and get their own
images.
