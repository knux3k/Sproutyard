// Noise from job code (decision 0353): the host's noise2, noise3 and fbm2, called by name.
// The test runs the table sampler and compares it with Rust and with a script, bit for bit.

export function sample(
  a: Float64Array,
  b: Float64Array,
  c: Float64Array,
  xs: Float64Array,
  ys: Float64Array,
  zs: Float64Array,
  seed: number,
  kind: number,
): void {
  for (let i = 0; i < a.length; i++) {
    a[i] = noise2(xs[i], ys[i], seed, kind);
    b[i] = noise3(xs[i], ys[i], zs[i], seed, kind);
    c[i] = fbm2(xs[i], ys[i], seed, kind, 4, 2, 0.5);
  }
}

// A height field: `w` samples per row, five octaves of gradient noise.
export function heights(h: Float32Array, w: i32, seed: number, start: i32): void {
  for (let i = 0; i < h.length; i++) {
    const at: i32 = start + i;
    const x: i32 = at % w;
    const y: i32 = ((at - x) / w) | 0;
    h[i] = fbm2(x * 0.01, y * 0.01, seed, 1, 5, 2, 0.5);
  }
}
