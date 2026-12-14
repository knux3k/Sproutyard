# 0400: Sixteen reflection probes, blended where their boxes overlap

Date: 2026-12-14. Status: accepted. Focuses 4 (graphics), 3 (performance). Roadmap package
REN-11.

## Context

Decision 0092 allowed four reflection probes, and a point inside several boxes used the one
with the lowest entity id, so a hall of rooms ran out of probes and showed a hard seam where
two boxes met.

## Options

1. Keep four, blend only.
2. Raise the cap and blend overlapping boxes by how deep the point is in each.
3. A clustered probe list like the light lists (decision 0380): needed only for many more
   probes than a scene shows at once.

## Decision

Option 2. Up to 16 probes per frame (lowest entity ids, as before), each a layer of the
probe texture array (350 KB each, made only when a scene has probes). The lit shader loops
over the frame's probes only (their count rides in the lights uniform). A point inside one
box reads it exactly as before, so every existing picture is unchanged. Inside several, the
pictures are weighted by depth into each box (0 at a face, 1 at the centre) and normalised;
the reflection's strength is the largest box weight.

## Consequences

- Focus 4: halls and room chains reflect their own room, with soft seams. Focus 3: the
  uniform grows by 384 bytes; the per-pixel loop runs over the probes the frame has.
- More than 16 probes still drops the highest ids; option 3 stays open for a later package.
