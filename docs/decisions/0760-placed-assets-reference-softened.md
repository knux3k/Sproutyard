# 0760: The placed-assets reference is compared softened

Status: accepted

## Problem

On the desktop GPU of the 2026-12-16 test pass, `placed-assets.png` (320 by 180) was 1.07%
of pixels over the threshold, against the 1% limit of decision 0006. The maximum difference
was 73 and every differing pixel lies on the checker floor's texture; nothing is wrong by
eye. This is the case decision 0734 describes for `surfaces`: which texture level a GPU picks
and how it filters is left to the implementation, so single pixels on a checker line land on
either side.

## Decision

`placed_assets_match_the_reference_image` compares both images after the 3 by 3 box blur
(`compare::soften`), as the `edges-*` and `surfaces` references do. The limits stay: at most
1% of pixels over 24, mean under 2.

## Consequences

- An isolated flipped checker pixel is spread over nine and falls under the threshold; a
  moved or missing object or a wrong colour still fails.
- Lavapipe still matches. The desktop GPU's number is rechecked in the next hardware pass.
