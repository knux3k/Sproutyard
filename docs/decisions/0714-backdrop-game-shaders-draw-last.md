# 0714: Backdrop game shaders draw after the other opaque draws

Date: 2026-12-03. Status: accepted.

## Context

The opaque pass draws its groups in key order, and the key starts with the asset name. A sky
dome drawn with a game shader (the way SHADERS.md recommends until REN-8) can sort before the
ground and everything on it. It is then drawn first, its shader runs on every pixel of the
screen, and the rest of the scene paints over it. On a mid-range card at headset size that was
measured as a large share of a frame's GPU time, spent on pixels nobody sees. Drawn
after the scene, the depth test drops the covered pixels before the shader runs, and the
picture does not change. A game must not rename its assets to steer the sort.

## Decision

- Option line `// @backdrop` (`ShaderOptions::backdrop`): an opaque game shader's draw groups
  come after every other group of the opaque pass, in key order among themselves.
- Nothing else changes: depth test and write, shadows, fog and blending follow the other
  options. Where no other draw covers a pixel, the backdrop is drawn there as before.

## Rejected

| Option | Why not |
| --- | --- |
| Sort every opaque group front to back | Breaks the instancing groups and changes draw order (and float sums) for every scene; a backdrop is the case that matters. |
| Wait for REN-8's background pass | The full sky package is larger and open; this option stays useful for far scenery after it. |
| A depth prepass for all frames | Doubles vertex work for every scene to save one big draw's pixels. |

## Consequences

A backdrop pays only for the pixels that show. Draw order is unchanged for every shader
without the option, so no reference image or state hash moves.
