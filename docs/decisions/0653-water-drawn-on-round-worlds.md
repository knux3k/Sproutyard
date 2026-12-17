# 0653: Water drawn on round worlds

Date: 2026-12-17. Status: accepted. Package WLD-20 (decision 0335). Focuses 4 (graphics),
3 (performance).

## Context

`FluidSurface` on a round field (PHY-15, decision 0608) was accepted and drew nothing: a
planet's lakes, seas and rivers could not be seen. Flat surfaces are built per chunk of 32 x 32
cells from corner levels, at three detail levels, rebuilt only where levels changed (WLD-10).

## Options

1. Bend in the vertex shader: the GPU maps flat face coordinates to the sphere each frame.
   Needs the face and the planet in every vertex, works in f32 on the GPU (a planet's radius
   costs centimetres of precision), and repeats the work every frame.
2. Bend on the CPU when a chunk is built, as terrain tile meshes are, and keep the frame of
   each patch while the chunk lives.

## Decision

Option 2.

- **Patches.** A chunk of the face strip that spans a face edge is split into one patch per
  face; each patch is meshed flat, bent and the patches appended into the chunk's one mesh.
  A chunk is placed at its anchor (a point on the sphere, f64, sent as f32 metres from the
  planet's origin), so vertex positions stay small.
- **No crack.** A corner on a patch's border reads the cells across a face edge through the
  edge table (`RoundJoin::step`), and the four cells round it are summed in id order, so both
  faces get the same bits. A vertex on a face edge takes its direction from the face that
  owns it (`canonical_vertex`). Test: twin vertices of water across an edge and a corner are
  within 1 mm.
- **Frame.** `Bend` keeps, per full-detail vertex, the point at height 0 from the anchor
  (worked in f64), the direction from the centre and two unit tangents: 48 bytes a vertex.
  The equal-angle map is separable, so it takes one `tan` per grid line. The mesh builder
  writes bent positions and normals directly (no second pass); levels are heights above the
  sphere.
- **Frames kept only while water moves.** A chunk keeps its frames while its levels change
  from one build to the next and drops them once still (or dry), so a world-wide sea of
  1,024-cell faces would not hold 300 MB of frames for still water; a chunk that wakes makes
  them again once.
- **Easing and look.** The flat shader eases along Y. The round shader eases along the
  normal: the CPU writes the unit normal scaled by `64 + easing`, the vertex stage splits it
  back. Ripples are laid on the three world planes and blended by the normal (triplanar), so
  no line shows where the normal turns from one axis to another. Foam, depth and flow colour
  come through the same vertex colours as on flat ground.
- **Skirts.** None on coarse chunks: corners match exactly, and a see-through wall along the
  edge showed as a line. Fine tiles on a face edge keep a 5 cm skirt hanging against the
  normal (tiles across an edge differ in cell order).
- **Levels.** A chunk's detail level comes from the 3D distance from the eye to its anchor,
  less half a chunk.

## Cost

Measured with callgrind (instruction counts; wall clock in the cloud container is too noisy),
one thread, 128-cell faces, a thin layer added over the whole field every tick so every chunk
rebuilds: `surface_tick` costs 1.095 times the same strip drawn flat (7.22 G instructions against 6.59 G; a first build cost 2.7 times, before the separable map, frames kept per chunk and bending inside the mesh builder). Bend frames cost one
`Bend::new` per chunk while it lives.

## Consequences

- Round worlds show their water: scene round-world/water (references near, far and across an
  edge), stability mode round-world-water-render.
- Flat surfaces are unchanged (same code path, reference images unchanged).
- Anchors are f32 metres from the planet's centre, as terrain tiles are: on an Earth-sized
  planet that is about half a metre of placement step (the view scale's far path covers
  distant views; close views of huge planets need an origin shift, not in this package).
- Not done: waves on a round sea; flow scrolling on the round shader moves in face
  coordinates, not world ones (it reads as drift, not as a seam).
