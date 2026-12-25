# 0833: A part library welded to a body surface

Status: accepted (ANI-14, first part: the library and the weld; drawing is decision 0834).

## Problem

A body may be built from hundreds of parts chosen per body. Parts made separately never meet
exactly: a gap or a shading seam shows at every join, worse as the body is shaped.

## Decision

- A body surface is one glTF file with one skinned mesh node per place, named by the place.
  Places meet where their pieces' open edges meet. A part library is a folder with one folder
  per place and one glTF file per variant (`place/variant.glb`); variant `none` is a cap that
  closes the place. Every mesh is skinned to the crowd bake's skeleton; joints meet the
  bake's by node name, so each file may have its own skin.
- Operation `anim_bake_parts` welds every part to its place and writes one library file
  (`sproutyard.parts 1`): per place its surface piece and its variants in name order (a
  body's variant byte 1 is the first). The same files give the same bytes.
- The weld: a part's open edges (edges of one triangle, vertices at one position joined) must
  all lie on its place's open edge, each vertex within `tolerance` (default 2 mm) of a vertex
  there. Each takes that vertex's position, normal and skin weights exactly, so the join has no
  gap and no normal jump at any shape: both sides are the same vertices skinned the same way.
  Vertices within `band` (default 3 cm) of the join blend from the surface's weights into
  their own, the four largest kept and summed to 1, ties in joint order. A part edge farther
  than the tolerance is refused with the part's name and the distance; nothing is written.
- A part is closed except where it meets its place: an open edge elsewhere is refused, since
  it would show a hole.
- Tangents are not carried: the engine's skinned meshes compute them, so they follow the
  welded normals.
- Limits: 512 places, 255 variants a place, 4,096 part files a library.

## Consequences

Adding a part is adding a file and baking again: no code. Place groups, cuts at joints and
worn layers (0846) build on the same weld and come with the drawing (0834) in later pull
requests of ANI-14.
