// snippet: sdf
// cost: a few arithmetic operations per call, no loops and no textures; `sdf_cover` is one
//   smoothstep.
// use: 2D sdf_circle, sdf_box, sdf_round_box, sdf_segment, sdf_ring, sdf_triangle; 3D sdf3_sphere,
//   sdf3_box, sdf3_round_box, sdf3_capsule, sdf3_torus; combine sdf_union/subtract/intersect and
//   sdf_smooth_union/subtract/intersect; read with sdf_cover, sdf_outline
//
// Signed distance helpers (REN-18, decision 0750), from the textbook formulas for each shape
// (the common ones every graphics course gives; none copied from a file). A result is the
// distance in the units of the arguments: negative inside, 0 on the edge, positive outside.
// Combine shapes by min, max and a smooth blend, then turn the distance into a pixel cover with
// `sdf_cover`. Shapes are centred on the origin: subtract the centre from the point first.

fn sdf_circle(p: vec2<f32>, r: f32) -> f32 {
    return length(p) - r;
}

// Box with half sizes `b`.
fn sdf_box(p: vec2<f32>, b: vec2<f32>) -> f32 {
    let q = abs(p) - b;
    return length(max(q, vec2<f32>(0.0))) + min(max(q.x, q.y), 0.0);
}

// Box with rounded corners of radius `r` (the size `b` includes the rounding).
fn sdf_round_box(p: vec2<f32>, b: vec2<f32>, r: f32) -> f32 {
    return sdf_box(p, b - vec2<f32>(r)) - r;
}

// Line segment from a to b, `r` thick on each side.
fn sdf_segment(p: vec2<f32>, a: vec2<f32>, b: vec2<f32>, r: f32) -> f32 {
    let pa = p - a;
    let ba = b - a;
    let h = clamp(dot(pa, ba) / max(dot(ba, ba), 1e-12), 0.0, 1.0);
    return length(pa - ba * h) - r;
}

// Ring of middle radius `r` and half width `w`.
fn sdf_ring(p: vec2<f32>, r: f32, w: f32) -> f32 {
    return abs(length(p) - r) - w;
}

// Triangle with corners a, b and c (any winding).
fn sdf_triangle(p: vec2<f32>, a: vec2<f32>, b: vec2<f32>, c: vec2<f32>) -> f32 {
    let e0 = b - a;
    let e1 = c - b;
    let e2 = a - c;
    let v0 = p - a;
    let v1 = p - b;
    let v2 = p - c;
    let q0 = v0 - e0 * clamp(dot(v0, e0) / dot(e0, e0), 0.0, 1.0);
    let q1 = v1 - e1 * clamp(dot(v1, e1) / dot(e1, e1), 0.0, 1.0);
    let q2 = v2 - e2 * clamp(dot(v2, e2) / dot(e2, e2), 0.0, 1.0);
    let s = sign(e0.x * e2.y - e0.y * e2.x);
    let d = min(
        min(vec2<f32>(dot(q0, q0), s * (v0.x * e0.y - v0.y * e0.x)), vec2<f32>(dot(q1, q1), s * (v1.x * e1.y - v1.y * e1.x))),
        vec2<f32>(dot(q2, q2), s * (v2.x * e2.y - v2.y * e2.x)),
    );
    return -sqrt(d.x) * sign(d.y);
}

fn sdf3_sphere(p: vec3<f32>, r: f32) -> f32 {
    return length(p) - r;
}

fn sdf3_box(p: vec3<f32>, b: vec3<f32>) -> f32 {
    let q = abs(p) - b;
    return length(max(q, vec3<f32>(0.0))) + min(max(q.x, max(q.y, q.z)), 0.0);
}

fn sdf3_round_box(p: vec3<f32>, b: vec3<f32>, r: f32) -> f32 {
    return sdf3_box(p, b - vec3<f32>(r)) - r;
}

// Capsule from a to b, radius r.
fn sdf3_capsule(p: vec3<f32>, a: vec3<f32>, b: vec3<f32>, r: f32) -> f32 {
    let pa = p - a;
    let ba = b - a;
    let h = clamp(dot(pa, ba) / max(dot(ba, ba), 1e-12), 0.0, 1.0);
    return length(pa - ba * h) - r;
}

// Torus lying in the xz plane: `t.x` the radius of the ring, `t.y` the radius of the tube.
fn sdf3_torus(p: vec3<f32>, t: vec2<f32>) -> f32 {
    let q = vec2<f32>(length(p.xz) - t.x, p.y);
    return length(q) - t.y;
}

fn sdf_union(a: f32, b: f32) -> f32 {
    return min(a, b);
}

// `a` with `b` cut out of it.
fn sdf_subtract(a: f32, b: f32) -> f32 {
    return max(a, -b);
}

fn sdf_intersect(a: f32, b: f32) -> f32 {
    return max(a, b);
}

// Blends two shapes over a width `k` (the polynomial smooth minimum): `k` 0 is the sharp union.
fn sdf_smooth_union(a: f32, b: f32, k: f32) -> f32 {
    let h = max(k - abs(a - b), 0.0) / max(k, 1e-6);
    return min(a, b) - h * h * k * 0.25;
}

fn sdf_smooth_subtract(a: f32, b: f32, k: f32) -> f32 {
    return -sdf_smooth_union(-a, b, k);
}

fn sdf_smooth_intersect(a: f32, b: f32, k: f32) -> f32 {
    return -sdf_smooth_union(-a, -b, k);
}

// How much of a pixel the shape covers, 0 to 1: 1 inside, 0 outside, a soft edge `width` wide
// centred on the surface (pass the size of one pixel in the units of `d`, for example
// `fwidth(d)`, for a clean edge; a bigger number is a soft glow).
fn sdf_cover(d: f32, width: f32) -> f32 {
    return 1.0 - smoothstep(-0.5 * width, 0.5 * width, d);
}

// A line of half thickness `h` along the edge, 0 to 1 (a border or an outline).
fn sdf_outline(d: f32, h: f32, width: f32) -> f32 {
    return sdf_cover(abs(d) - h, width);
}
