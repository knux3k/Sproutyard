# Noise

`engine.noise2(x, y, seed?, kind?)` and `engine.noise3(x, y, z, seed?, kind?)` give a smooth
random value from -1 to 1 for a point; the same inputs give the same bits on every machine.
`engine.fbm2(x, y, seed?, kind?, octaves?, lacunarity?, gain?)` adds layers: each of `octaves`
(1 to 16, default 4) is `lacunarity` times finer (default 2) and `gain` times weaker (default
0.5); the sum stays in -1 to 1.

`kind` is 0 value (blobby, cheapest), 1 gradient (default, the usual Perlin look) or 2
simplex. Another `seed` is another field. Sample at a small scale (`x * 0.05`): one unit is
one noise cell. Unity's `Mathf.PerlinNoise` is `0.5 + 0.5 * engine.noise2(x, y)`.

Noise reads no state and runs no timer, so it never changes a hash by itself. Job TypeScript
calls `noise2(x, y, seed, kind)`, `noise3` and `fbm2` by name with every argument given, and
gets the same numbers as a script and as Rust code (`engine_core::noise`). A job that fills a
1,024 by 1,024 height array takes a fraction of a second.

Check: sample the same point twice and compare, or fill an array in a job and hash it.
