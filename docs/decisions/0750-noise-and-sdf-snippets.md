# 0750: Noise and signed distance snippets for game shaders

Date: 2026-12-13. Status: accepted.

## Context

Game shaders (decision 0181) have every hook a look needs, but the building blocks are left to
each author: a hash, value and gradient noise, fractal sums, cellular patterns, and the
distance formulas for shapes. Each game wrote them again, long, into the context of the agent
that makes the shader. The GLSL study of 2026-12-13 asked for a tested library (focus 2, token
use) and named noise and SDF helpers as its base.

## Decision

- Two snippets of the library of REN-17, `noise` and `sdf`, in
  `crates/engine-render/src/shaders/lib/`. A game source pulls each in with
  `// @include noise` or `// @include sdf`. Every top-level name starts with the snippet's
  name, no bindings, no globals, so nothing clashes and unused functions cost nothing.
- Noise: the PCG hash on whole-number cells (`noise_pcg`, `noise_hash2/3`), value noise
  (0 to <1), gradient noise (-1 to 1, zero on the lattice), cellular F1 and F2 in 2D and 3D,
  fractal sums of value and gradient noise (octaves held to 1..8, turned and moved per octave),
  and a warp. Same cell, same number, on every machine: the hash is integer arithmetic. Simplex
  noise is left out: gradient noise does the same job at this cost.
- SDF: 2D circle, box, rounded box, segment, ring, triangle; 3D sphere, box, rounded box,
  capsule, torus; union, subtract, intersect and their smooth forms; `sdf_cover` and
  `sdf_outline` turn a distance into a pixel cover.
- Provenance: written fresh from the published techniques (O'Neill's PCG output function,
  Perlin's improved gradient noise, Worley's cellular pattern, the textbook distance formulas
  and the polynomial smooth minimum). No file was copied, so no licence row is needed. Sources
  that are non-commercial (Shadertoy defaults, The Book of Shaders, LYGIA) were not read for
  code.
- Proof: `crates/engine-render/tests/noise_sdf.rs` runs the snippets as a compute shader and
  compares with numbers worked out on the CPU: the hashes bit for bit, cellular F1 and F2
  against a CPU search, SDF shapes against known distances, ranges and lattice values.

## Consequences

- A shader that wants noise writes one `@include` line instead of 100 lines of WGSL.
- Changing a hash changes every game's pattern: the numbers are part of the contract, and the
  test pins them.
