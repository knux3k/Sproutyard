# 0903: The frame's lists stay new each frame

Date: 2026-12-25. Status: accepted. On decision 0902. Focus 3 (performance).

## Question

`extract` builds a new `FrameData` every frame, with new lists (meshes, bulk draws, water,
sprites, lights and the rest), and drops last frame's. Keeping last frame's `FrameData` and
refilling its lists in place (`clear()` keeps their room) would save the lists' growth. Is
that worth an `extract_into` used by the window, OpenXR and offscreen loops?

## Measured

Release build, a scene with a camera and 150 entries in each list (300 meshes, 150 bulk
draws from a hook, 150 water, sprites, point lights, decals, emitters, screen texts and
see-through entries), median of 2,000 frames, four runs:

- `extract`: 134 to 173 us a frame, 1,393 allocations.
- The nine lists filled from empty and the old ones dropped, against the same lists cleared
  and refilled with the same elements: 17 to 21 us a frame saved, and 64 allocations (the
  lists' growth; what the elements hold is allocated either way).

The example scenes with terrain, scatter and water spend 0.14 to 0.21 ms a frame in all of
`extract` (`sproutyard bench`, 320x180, lavapipe).

## Decision

Kept as is. The most refilling could save is about 0.02 ms a frame on a busy scene, under the
0.05 ms a change must win to be worth a second way to extract and the state it keeps between
frames. The elements' own allocations (bulk draw transforms and names, UI text) are the larger
part, and are not changed by reusing the lists.
