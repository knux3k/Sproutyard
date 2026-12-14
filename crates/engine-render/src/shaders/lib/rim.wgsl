// snippet: rim
// cost: a dot product and a smoothstep per pixel
// use: rim_amount(n, v, width, soft), rim_light(s, i, color, width, soft), rim_flash(s, i, color, k)
// Written for Sproutyard (decision 0752). Light round the silhouette, and a hit flash.

// 0 where the surface faces the viewer `v` (toward the eye), rising to 1 at the silhouette;
// width 0 to 1 is how far in the rim reaches, soft its edge.
fn rim_amount(n: vec3<f32>, v: vec3<f32>, width: f32, soft: f32) -> f32 {
    let edge = 1.0 - max(dot(n, v), 0.0);
    let w = max(soft, 1e-3) * 0.5;
    let start = 1.0 - clamp(width, 0.0, 1.0);
    return smoothstep(start - w, start + w, edge);
}

// Adds a rim of `color` light (linear, may exceed 1 for bloom) to the surface's emissive.
fn rim_light(s: ptr<function, Surface>, i: SurfaceIn, color: vec3<f32>, width: f32, soft: f32) {
    let v = normalize(i.eye - i.world_pos);
    (*s).emissive += color * rim_amount((*s).normal, v, width, soft);
}

// A hit or selection flash: k 0 none to 1 full; the whole surface glows `color`, brightest
// round the edge so the shape still reads.
fn rim_flash(s: ptr<function, Surface>, i: SurfaceIn, color: vec3<f32>, k: f32) {
    let v = normalize(i.eye - i.world_pos);
    let edge = rim_amount((*s).normal, v, 0.6, 1.0);
    (*s).emissive += color * (clamp(k, 0.0, 1.0) * (0.6 + 0.4 * edge));
}
