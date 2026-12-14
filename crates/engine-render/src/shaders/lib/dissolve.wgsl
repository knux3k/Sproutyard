// snippet: dissolve
// cost: a compare and a smoothstep per pixel, plus whatever gives the noise value
// use: dissolve_cut(s, n, amount, edge, glow), dissolve_noise(p)
// Written for Sproutyard (decision 0752). Burns a surface away along a noise value with a
// glowing edge (spawn, death, teleport). Opaque shaders cut with `discard`; add
// `// @cut_shadows` so the shadow burns away too.

// n: the noise at this point, 0 to 1 (a texture, `dissolve_noise` or any snippet's noise);
// amount: 0 whole to 1 gone; edge: width of the glowing band in noise units; glow: its
// light (linear, may exceed 1 for bloom).
fn dissolve_cut(s: ptr<function, Surface>, n: f32, amount: f32, edge: f32, glow: vec3<f32>) {
    let e = max(edge, 1e-3);
    let front = clamp(amount, 0.0, 1.0) * (1.0 + e);
    if (n < front - e) {
        discard;
    }
    (*s).emissive += glow * (1.0 - smoothstep(front - e, front, n));
}

// A cheap smooth 3D value noise, 0 to 1, about one feature per unit of `p`; enough for a
// dissolve. Integer hash, the same on every GPU.
fn dissolve_hash(c: vec3<i32>) -> f32 {
    var h = bitcast<u32>(c.x) * 0x8da6b343u ^ bitcast<u32>(c.y) * 0xd8163841u ^ bitcast<u32>(c.z) * 0xcb1ab31fu;
    h = (h ^ (h >> 16u)) * 0x7feb352du;
    h = (h ^ (h >> 15u)) * 0x846ca68bu;
    h = h ^ (h >> 16u);
    return f32(h >> 8u) / 16777216.0;
}

fn dissolve_noise(p: vec3<f32>) -> f32 {
    let c = floor(p);
    let f = p - c;
    let u = f * f * (3.0 - 2.0 * f);
    let i = vec3<i32>(c);
    let x00 = mix(dissolve_hash(i), dissolve_hash(i + vec3<i32>(1, 0, 0)), u.x);
    let x10 = mix(dissolve_hash(i + vec3<i32>(0, 1, 0)), dissolve_hash(i + vec3<i32>(1, 1, 0)), u.x);
    let x01 = mix(dissolve_hash(i + vec3<i32>(0, 0, 1)), dissolve_hash(i + vec3<i32>(1, 0, 1)), u.x);
    let x11 = mix(dissolve_hash(i + vec3<i32>(0, 1, 1)), dissolve_hash(i + vec3<i32>(1, 1, 1)), u.x);
    return mix(mix(x00, x10, u.y), mix(x01, x11, u.y), u.z);
}
