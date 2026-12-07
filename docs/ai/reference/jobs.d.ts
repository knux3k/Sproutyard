// Sproutyard job TypeScript prelude (decision 0030, docs/ai/JOBS-TS.md).
//
// Job files are ordinary TypeScript that also compiles to WebAssembly. Add this file to your
// editor or `tsc` inputs so the job-only names below type-check:
//   tsc --noEmit --strict --lib es2020 jobs.d.ts my.job.ts
//
// Types job code may use: number (64-bit float), i32 (32-bit integer), boolean,
// Float32Array, Float64Array, Int32Array (parameters only), void (return type).

/** A 32-bit signed integer. At run time in a JavaScript engine it is a plain number. */
type i32 = number;

// Noise (decision 0353): the same functions as `engine.noise2`, `noise3` and `fbm2` in scripts and
// `engine_core::noise` in Rust, bit for bit. Every argument is required here. Results are in
// [-1, 1]. `kind`: 0 value, 1 gradient, 2 simplex. `octaves` is 1 to 16.
declare function noise2(x: number, y: number, seed: number, kind: number): number;
declare function noise3(x: number, y: number, z: number, seed: number, kind: number): number;
declare function fbm2(x: number, y: number, seed: number, kind: number, octaves: number, lacunarity: number, gain: number): number;
