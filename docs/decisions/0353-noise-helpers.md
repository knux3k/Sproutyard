# 0353: Noise helpers

Date: 2026-12-07. Status: accepted. Focuses 1 (modularity), 3 (performance). Roadmap package
CORE-8.

## Context

Terrain, clouds, shake and variation start from noise. Each game copied its own, and the
porting table listed `Mathf.PerlinNoise` as a gap. Scripts, job TypeScript and Rust game
modules must agree to the bit, or a height field made in a job would differ from one a script
samples to place a tree.

## Options

1. Write the noise in each host (JavaScript prelude, WebAssembly, Rust). Three copies drift.
2. Write it once in TypeScript and compile it for jobs. Slower in scripts, and jobs have no
   shared code between files.
3. One Rust implementation in the core, called by every host.

## Decision

Option 3: `crates/engine-core/src/noise.rs`.

- Value, gradient (improved Perlin) and simplex noise in 2D and 3D, `Kind` picks one. Lattice
  points come from a murmur3-style integer hash of seed and cell; the arithmetic between them
  is `+ - * /` and `libm::floor` on `f64`, so results are bit-equal on every platform. Output is
  in -1 to 1 (tests show no sample reaches either end, so the final clamps never act).
- `fbm2` and `fbm3` add octaves (1 to 16, clamped), each with seed `seed + octave`, divided by
  the total weight. A non-finite input or one beyond 1e9 gives 0.
- Pure functions, no resource, no component: nothing to save or hash, no scene changes. The
  drift hash and every pinned hash are unchanged.
- Scripts: `engine.noise2`, `noise3`, `fbm2` with defaults (seed 0, gradient, 4 octaves, 2,
  0.5), in the prelude over host functions. Jobs: three `noise` imports in the WebAssembly
  module, called by plain name, all arguments required, a file function of the same name wins.
  Both call the core functions, so equality holds by construction and a test checks it.
- `kind` is a number (0, 1, 2) in all hosts so a job and a script read the same table.
- `fbm3` exists in Rust only for now; scripts and jobs can add it when a package needs it.

## Consequences

- Test `crates/engine-jobs-ts/tests/noise.rs`: 64 inputs give identical bits in Rust, a
  script and a job for all three kinds. A job filling 1,024 x 1,024 with five octaves takes
  about 0.27 s in a debug build on a cloud container.
- Focus 2: one short page in the write-script skill, no new operation.
- WLD-3 (terrain) and WLD-4 can build on it. Changing any constant or the hash changes every
  world made with noise, so `noise::tests::pinned_values_guard_against_accidental_changes`
  pins six samples.
