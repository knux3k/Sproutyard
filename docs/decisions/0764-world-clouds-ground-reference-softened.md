# 0764: The world-clouds ground reference is compared softened

Status: accepted

## Problem

After REN-20 (decision 0654) the ARM64 test job failed `the_planet_from_its_ground`:
`world-clouds-ground.png` (320 by 180) was 1.16% of pixels over the threshold against the 1%
limit of decision 0006, maximum 156, mean 0.68. The ARM64 image, printed from a probe run,
differs from the x86-64 one only along the edges of the clouds seen from the ground: 667
single pixels, all on an edge, nothing moved or missing. Seen from below over a long path, a
trace of cloud density is already opaque, so each cloud edge steps from sky to cloud within
one pixel, and a last-bit difference in the noise between the two lavapipe builds (128-bit
NEON, 256-bit AVX) lands an edge pixel on the other side. The orbit view of the same scene
stays within the plain limit on both (0.002% on ARM64).

A softer edge was tried in the shell (alpha ramped over half the density): it changed the
look from above far more than the fault it fixed (16% of `clouds-above-front` over the
threshold, thinner cover and a darker far haze), so the look stays.

## Decision

`the_planet_from_its_ground` compares both images after the 3 by 3 box blur
(`compare::soften`), as `edges-*`, `surfaces` (0734) and `placed-assets` (0760) do. The
limits stay: at most 1% of pixels over 24, mean under 2. The orbit view keeps the plain
comparison.

## Consequences

- The ARM64 image compares at 0.59% over the threshold (maximum 48); x86-64 lavapipe still
  matches bit for bit. A moved, missing or recoloured cloud still fails.
- Hard cloud edges from below stay a known look trait; softening them belongs to a look pass
  that judges every cloud view together, not to a test fix.
