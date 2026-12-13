// snippet: noise
// cost: value 2D about 4 hashes, 3D 8; gradient 2D 4 hashes, 3D 8; cellular 2D 9 and 3D 27 cells;
//   fbm costs `octaves` times its base noise (at most 8). Nothing runs unless called.
// use: noise_value2/3 (0..1), noise_gradient2/3 (-1..1), noise_cellular2/3 (F1, F2 distances),
//   noise_fbm2/3 and noise_gfbm2/3, noise_warp2, noise_hash2/3 (0..1), noise_pcg (u32)
//
// Noise for game shaders (REN-18, decision 0750). Written from the techniques, not copied from
// any file: the integer hash is the PCG output function (O'Neill, 2014), the blends are the
// quintic fade of improved gradient noise (Perlin, 2002). Every result depends only on the
// arguments, so the same cell gives the same number on every machine and in every frame.
// Cells are whole numbers: scale the point first (`noise_value2(uv * 8.0)` has 8 cells).

// One round of the PCG hash: a good spread of 32 bits from any 32 bits.
fn noise_pcg(v: u32) -> u32 {
    let state = v * 747796405u + 2891336453u;
    let word = ((state >> ((state >> 28u) + 4u)) ^ state) * 277803737u;
    return (word >> 22u) ^ word;
}

fn noise_cell2(c: vec2<i32>) -> u32 {
    return noise_pcg(bitcast<u32>(c.x) + noise_pcg(bitcast<u32>(c.y)));
}

fn noise_cell3(c: vec3<i32>) -> u32 {
    return noise_pcg(bitcast<u32>(c.x) + noise_pcg(bitcast<u32>(c.y) + noise_pcg(bitcast<u32>(c.z))));
}

// The top 24 bits as a number from 0 up to but not including 1 (exact in f32).
fn noise_unit(h: u32) -> f32 {
    return f32(h >> 8u) * (1.0 / 16777216.0);
}

// A number 0 to <1 for a whole-number cell.
fn noise_hash2(c: vec2<i32>) -> f32 {
    return noise_unit(noise_cell2(c));
}

fn noise_hash3(c: vec3<i32>) -> f32 {
    return noise_unit(noise_cell3(c));
}

fn noise_fade(t: vec2<f32>) -> vec2<f32> {
    return t * t * t * (t * (t * 6.0 - 15.0) + 10.0);
}

fn noise_fade3(t: vec3<f32>) -> vec3<f32> {
    return t * t * t * (t * (t * 6.0 - 15.0) + 10.0);
}

// Value noise, 0 to <1: the cell hashes blended smoothly. Equals `noise_hash2` at whole numbers.
fn noise_value2(p: vec2<f32>) -> f32 {
    let i = floor(p);
    let f = p - i;
    let c = vec2<i32>(i);
    let u = noise_fade(f);
    let a = noise_hash2(c);
    let b = noise_hash2(c + vec2<i32>(1, 0));
    let d = noise_hash2(c + vec2<i32>(0, 1));
    let e = noise_hash2(c + vec2<i32>(1, 1));
    return mix(mix(a, b, u.x), mix(d, e, u.x), u.y);
}

fn noise_value3(p: vec3<f32>) -> f32 {
    let i = floor(p);
    let f = p - i;
    let c = vec3<i32>(i);
    let u = noise_fade3(f);
    let x00 = mix(noise_hash3(c), noise_hash3(c + vec3<i32>(1, 0, 0)), u.x);
    let x10 = mix(noise_hash3(c + vec3<i32>(0, 1, 0)), noise_hash3(c + vec3<i32>(1, 1, 0)), u.x);
    let x01 = mix(noise_hash3(c + vec3<i32>(0, 0, 1)), noise_hash3(c + vec3<i32>(1, 0, 1)), u.x);
    let x11 = mix(noise_hash3(c + vec3<i32>(0, 1, 1)), noise_hash3(c + vec3<i32>(1, 1, 1)), u.x);
    return mix(mix(x00, x10, u.y), mix(x01, x11, u.y), u.z);
}

// Unit gradient of a 2D cell corner: four axes and four diagonals.
fn noise_grad2(h: u32) -> vec2<f32> {
    let s = vec2<f32>(select(-1.0, 1.0, (h & 1u) != 0u), select(-1.0, 1.0, (h & 2u) != 0u));
    let axis = select(vec2<f32>(s.x, 0.0), vec2<f32>(0.0, s.y), (h & 8u) != 0u);
    return select(s * 0.70710678, axis, (h & 4u) != 0u);
}

// Unit gradient of a 3D cell corner: the twelve edge directions of a cube.
fn noise_grad3(h: u32) -> vec3<f32> {
    let s = vec3<f32>(
        select(-1.0, 1.0, (h & 1u) != 0u),
        select(-1.0, 1.0, (h & 2u) != 0u),
        select(-1.0, 1.0, (h & 4u) != 0u),
    );
    let k = (h >> 3u) % 3u;
    // Zero out one axis per direction: x, y or z.
    let m = vec3<f32>(select(1.0, 0.0, k == 0u), select(1.0, 0.0, k == 1u), select(1.0, 0.0, k == 2u));
    return s * m * 0.70710678;
}

// Gradient (Perlin style) noise, -1 to 1, zero at whole numbers: no blocky look, flowing blobs.
fn noise_gradient2(p: vec2<f32>) -> f32 {
    let i = floor(p);
    let f = p - i;
    let c = vec2<i32>(i);
    let u = noise_fade(f);
    let a = dot(noise_grad2(noise_cell2(c)), f);
    let b = dot(noise_grad2(noise_cell2(c + vec2<i32>(1, 0))), f - vec2<f32>(1.0, 0.0));
    let d = dot(noise_grad2(noise_cell2(c + vec2<i32>(0, 1))), f - vec2<f32>(0.0, 1.0));
    let e = dot(noise_grad2(noise_cell2(c + vec2<i32>(1, 1))), f - vec2<f32>(1.0, 1.0));
    return mix(mix(a, b, u.x), mix(d, e, u.x), u.y) * 1.4142136;
}

fn noise_gradient3(p: vec3<f32>) -> f32 {
    let i = floor(p);
    let f = p - i;
    let c = vec3<i32>(i);
    let u = noise_fade3(f);
    var v: array<f32, 8>;
    for (var k = 0; k < 8; k = k + 1) {
        let o = vec3<i32>(k & 1, (k >> 1u) & 1, (k >> 2u) & 1);
        v[k] = dot(noise_grad3(noise_cell3(c + o)), f - vec3<f32>(o));
    }
    let x00 = mix(v[0], v[1], u.x);
    let x10 = mix(v[2], v[3], u.x);
    let x01 = mix(v[4], v[5], u.x);
    let x11 = mix(v[6], v[7], u.x);
    return mix(mix(x00, x10, u.y), mix(x01, x11, u.y), u.z) * 1.4142136;
}

// Cellular (Worley) noise: distances to the nearest (x) and second nearest (y) of one jittered
// point per cell. x is 0 at a point; y - x is near 0 on the edges between cells (cracks, scales,
// bubbles). Cells are 1 wide, so x < 1.
fn noise_cellular2(p: vec2<f32>) -> vec2<f32> {
    let i = floor(p);
    let c = vec2<i32>(i);
    var f1 = 8.0;
    var f2 = 8.0;
    for (var y = -1; y <= 1; y = y + 1) {
        for (var x = -1; x <= 1; x = x + 1) {
            let o = vec2<i32>(x, y);
            let h = noise_cell2(c + o);
            let jitter = vec2<f32>(noise_unit(h), noise_unit(noise_pcg(h)));
            let d = distance(p, i + vec2<f32>(o) + jitter);
            f2 = min(f2, max(f1, d));
            f1 = min(f1, d);
        }
    }
    return vec2<f32>(f1, f2);
}

fn noise_cellular3(p: vec3<f32>) -> vec2<f32> {
    let i = floor(p);
    let c = vec3<i32>(i);
    var f1 = 8.0;
    var f2 = 8.0;
    for (var z = -1; z <= 1; z = z + 1) {
        for (var y = -1; y <= 1; y = y + 1) {
            for (var x = -1; x <= 1; x = x + 1) {
                let o = vec3<i32>(x, y, z);
                let h = noise_cell3(c + o);
                let h2 = noise_pcg(h);
                let jitter = vec3<f32>(noise_unit(h), noise_unit(h2), noise_unit(noise_pcg(h2)));
                let d = distance(p, i + vec3<f32>(o) + jitter);
                f2 = min(f2, max(f1, d));
                f1 = min(f1, d);
            }
        }
    }
    return vec2<f32>(f1, f2);
}

// Fractal sum of value noise, 0 to <1: each octave twice as fine and half as strong, turned and
// moved so the cell grid does not show. `octaves` is held to 1..8 (cost grows with it).
fn noise_fbm2(p: vec2<f32>, octaves: i32) -> f32 {
    var q = p;
    var sum = 0.0;
    var amp = 0.5;
    var norm = 0.0;
    for (var k = 0; k < clamp(octaves, 1, 8); k = k + 1) {
        sum = sum + amp * noise_value2(q);
        norm = norm + amp;
        q = vec2<f32>(q.x * 1.6 - q.y * 1.2, q.x * 1.2 + q.y * 1.6) + vec2<f32>(17.3, 9.7);
        amp = amp * 0.5;
    }
    return sum / norm;
}

fn noise_fbm3(p: vec3<f32>, octaves: i32) -> f32 {
    var q = p;
    var sum = 0.0;
    var amp = 0.5;
    var norm = 0.0;
    for (var k = 0; k < clamp(octaves, 1, 8); k = k + 1) {
        sum = sum + amp * noise_value3(q);
        norm = norm + amp;
        q = vec3<f32>(q.x * 1.6 - q.y * 1.2, q.x * 1.2 + q.y * 1.6, q.z * 2.0) + vec3<f32>(17.3, 9.7, 5.1);
        amp = amp * 0.5;
    }
    return sum / norm;
}

// The same sum of gradient noise, -1 to 1 (clouds, marble, terrain height).
fn noise_gfbm2(p: vec2<f32>, octaves: i32) -> f32 {
    var q = p;
    var sum = 0.0;
    var amp = 0.5;
    var norm = 0.0;
    for (var k = 0; k < clamp(octaves, 1, 8); k = k + 1) {
        sum = sum + amp * noise_gradient2(q);
        norm = norm + amp;
        q = vec2<f32>(q.x * 1.6 - q.y * 1.2, q.x * 1.2 + q.y * 1.6) + vec2<f32>(17.3, 9.7);
        amp = amp * 0.5;
    }
    return sum / norm;
}

fn noise_gfbm3(p: vec3<f32>, octaves: i32) -> f32 {
    var q = p;
    var sum = 0.0;
    var amp = 0.5;
    var norm = 0.0;
    for (var k = 0; k < clamp(octaves, 1, 8); k = k + 1) {
        sum = sum + amp * noise_gradient3(q);
        norm = norm + amp;
        q = vec3<f32>(q.x * 1.6 - q.y * 1.2, q.x * 1.2 + q.y * 1.6, q.z * 2.0) + vec3<f32>(17.3, 9.7, 5.1);
        amp = amp * 0.5;
    }
    return sum / norm;
}

// Moves a point by value noise, up to `amount` along each axis: feed the result to another noise
// for swirled, watery or marbled patterns.
fn noise_warp2(p: vec2<f32>, amount: f32) -> vec2<f32> {
    let w = vec2<f32>(noise_value2(p + vec2<f32>(5.2, 1.3)), noise_value2(p + vec2<f32>(1.7, 9.2)));
    return p + (w * 2.0 - 1.0) * amount;
}
