# 0734: References dominated by texture and alpha-test edges are compared softened

Status: accepted

## Problem

On the desktop GPU of the owner pass (2026-12-10) five reference images were just over the
1% limit of decision 0006: `edges-plain`, `edges-1x` and `edges-specular` 1.04%,
`edges-post` 1.15%, `surfaces` 1.62%, each with a mean difference near 1/255 and nothing
wrong by eye. All five are mostly edges that come from textures: alpha-tested leaf cards in
the foliage scene, checker textures on the surfaces scene. Which texture level a GPU picks
at a pixel, and how exactly it filters, is left to the implementation, so single pixels on
those edges land on the other side of the alpha test or the checker line. The output is
right; a per-pixel comparison of such an image is stricter than the GPUs are.

## Decision

The foliage scene's images (all of `edges-*`, as `edges` and `edges-cutouts` already were
since decision 0384) and `surfaces` are compared after the 3 by 3 box blur
(`compare::soften`). The limits stay: at most 1% of pixels over 24, mean under 2.

## Consequences

- An isolated flipped pixel is spread over nine and falls under the threshold; a shape
  that moved, a missing object or a wrong colour still fails. Modelled with the measured
  share of flipped edge pixels on the references themselves, the softened comparison gives
  0.36 to 0.70%. A whole edge moved by one pixel still gives 6 to 10% either way.
- Lavapipe still matches bit for bit. The desktop GPU's numbers wait for the next owner pass
  (UNVERIFIED.md).
