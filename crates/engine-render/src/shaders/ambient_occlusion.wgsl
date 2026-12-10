// Ambient occlusion on screen (REN-4, decision 0386). Three full-screen passes over a
// half-resolution image of one view, run before that view's world is drawn:
//
// 1. `fs_occlusion`: from the view's depth (drawn at half resolution by the depth pass), how
//    much of the hemisphere above each point nearby surfaces hide. Taps spiral out in screen
//    space over the projected `radius`; each tap counts by the cosine between the surface
//    normal and the direction to the surface it hit, fading to nothing at `radius`, so a
//    far background is never darkened by a foreground edge (no halos).
// 2. `fs_blur_x`, then `fs_blur_y`: a separable blur that skips taps whose depth differs, so
//    the occlusion of a near object never bleeds onto the background behind it.
//
// Output (two channels, 16-bit float): r = light left (1 = open, 0 = fully hidden), g = the
// point's depth along the view direction in meters (`FAR_KEY` for sky). The lit shader reads
// both: it upsamples with the depth so edges stay sharp (`screen_occlusion` in pbr.wgsl).
// The whole view is stretched over the image, so views of any size share one image.

struct ViewU {
    view_proj: mat4x4<f32>,
    eye: vec4<f32>,
    inv_view_proj: mat4x4<f32>,
    cluster: vec4<f32>,
    viewport: vec4<f32>,
};

struct OcclusionU {
    // radius (m), intensity, samples, blur taps on each side
    params: vec4<f32>,
};

// Depth key of the sky: larger than any key of a surface, and a 16-bit float.
const FAR_KEY: f32 = 65000.0;
const TAU: f32 = 6.2831853;

@group(0) @binding(0) var<uniform> view: ViewU;
@group(1) @binding(0) var<uniform> occlusion: OcclusionU;
@group(1) @binding(1) var depth_tex: texture_depth_2d;
@group(1) @binding(2) var src_tex: texture_2d<f32>;

@vertex
fn vs_full(@builtin(vertex_index) i: u32) -> @builtin(position) vec4<f32> {
    let uv = vec2<f32>(f32((i << 1u) & 2u), f32(i & 2u));
    return vec4<f32>(uv * 2.0 - 1.0, 0.0, 1.0);
}

// The direction the camera looks along: the depth row of the view-projection is a multiple of
// it for perspective and orthographic cameras alike.
fn forward() -> vec3<f32> {
    return normalize(vec3<f32>(view.view_proj[0].z, view.view_proj[1].z, view.view_proj[2].z));
}

fn image_size() -> vec2<i32> {
    return vec2<i32>(textureDimensions(depth_tex));
}

// The world position seen at texel `px` (w = 1), or w = 0 for sky and outside the image (a
// clamped neighbour would repeat the centre and bend the normal at the image's border).
fn world_at(px: vec2<i32>) -> vec4<f32> {
    if (any(px < vec2<i32>(0)) || any(px >= image_size())) {
        return vec4<f32>(0.0);
    }
    let d = textureLoad(depth_tex, px, 0);
    if (d >= 1.0) {
        return vec4<f32>(0.0);
    }
    let uv = (vec2<f32>(px) + 0.5) / vec2<f32>(image_size());
    let p = view.inv_view_proj * vec4<f32>(uv.x * 2.0 - 1.0, 1.0 - uv.y * 2.0, d, 1.0);
    return vec4<f32>(p.xyz / p.w, 1.0);
}

// Where world point `p` lands, in texels of the image.
fn to_texels(p: vec3<f32>) -> vec2<f32> {
    let h = view.view_proj * vec4<f32>(p, 1.0);
    let ndc = h.xy / h.w;
    return vec2<f32>(ndc.x * 0.5 + 0.5, 0.5 - ndc.y * 0.5) * vec2<f32>(image_size());
}

// The step to the neighbour on one axis that continues the surface best: the one whose depth
// changes least, so a normal at an edge belongs to the surface the pixel is on.
fn surface_step(c: vec3<f32>, minus: vec4<f32>, plus: vec4<f32>, fwd: vec3<f32>) -> vec3<f32> {
    let cost_minus = select(1e30, abs(dot(c - minus.xyz, fwd)), minus.w > 0.5);
    let cost_plus = select(1e30, abs(dot(plus.xyz - c, fwd)), plus.w > 0.5);
    if (cost_plus < cost_minus) {
        return plus.xyz - c;
    }
    if (cost_minus < 1e30) {
        return c - minus.xyz;
    }
    return vec3<f32>(0.0);
}

@fragment
fn fs_occlusion(@builtin(position) pos: vec4<f32>) -> @location(0) vec4<f32> {
    let px = vec2<i32>(pos.xy);
    let c4 = world_at(px);
    if (c4.w < 0.5) {
        return vec4<f32>(1.0, FAR_KEY, 0.0, 1.0);
    }
    let c = c4.xyz;
    let fwd = forward();
    let key = dot(c - view.eye.xyz, fwd);
    let dx = surface_step(c, world_at(px - vec2<i32>(1, 0)), world_at(px + vec2<i32>(1, 0)), fwd);
    let dy = surface_step(c, world_at(px - vec2<i32>(0, 1)), world_at(px + vec2<i32>(0, 1)), fwd);
    // Toward the viewer: the eye for a perspective camera, against the view direction for an
    // orthographic one (its w row has no position part).
    let w_row = vec3<f32>(view.view_proj[0].w, view.view_proj[1].w, view.view_proj[2].w);
    let to_viewer = select(-fwd, normalize(view.eye.xyz - c), dot(w_row, w_row) > 1e-12);
    var n = cross(dx, dy);
    if (dot(n, n) < 1e-20) {
        n = to_viewer;
    }
    n = normalize(n);
    if (dot(n, to_viewer) < 0.0) {
        n = -n;
    }

    let radius = occlusion.params.x;
    // The radius in texels at this point, along the camera's right.
    let right = normalize(vec3<f32>(view.view_proj[0].x, view.view_proj[1].x, view.view_proj[2].x));
    let size = vec2<f32>(image_size());
    let reach = min(length(to_texels(c + right * radius) - to_texels(c)), 0.25 * size.y);
    if (reach < 1.0) {
        return vec4<f32>(1.0, key, 0.0, 1.0);
    }
    // Interleaved gradient noise turns the spiral per pixel; the blur evens it out.
    let spin = fract(52.9829189 * fract(dot(pos.xy, vec2<f32>(0.06711056, 0.00583715))));
    let samples = u32(occlusion.params.z);
    let r2 = radius * radius;
    var sum = 0.0;
    for (var i = 0u; i < samples; i = i + 1u) {
        let along = (f32(i) + 0.5) / f32(samples);
        let angle = (along * 7.0 + spin) * TAU;
        let at = pos.xy + vec2<f32>(cos(angle), sin(angle)) * along * reach;
        // Taps outside the image see nothing (open), as a tap on the sky.
        let q = world_at(vec2<i32>(floor(at)));
        if (q.w < 0.5) {
            continue;
        }
        let v = q.xyz - c;
        let vv = dot(v, v);
        if (vv < 1e-10) {
            continue;
        }
        // Cosine to the hit, less a small angle so flat or finely curved surfaces do not
        // hide themselves, fading with distance to nothing at the radius.
        let cosine = dot(v, n) * inverseSqrt(vv) - 0.1;
        sum += max(cosine, 0.0) * max(1.0 - vv / r2, 0.0);
    }
    let hidden = 4.0 * sum / f32(samples);
    let open = clamp(1.0 - occlusion.params.y * hidden, 0.0, 1.0);
    return vec4<f32>(open, key, 0.0, 1.0);
}

// One axis of the edge-aware blur: Gaussian taps that count only where the depth key is close
// to the centre's (the tolerance grows with the tap's distance for sloped surfaces).
fn blur(pos: vec4<f32>, dir: vec2<i32>) -> vec4<f32> {
    let px = vec2<i32>(pos.xy);
    let c = textureLoad(src_tex, px, 0).rg;
    if (c.y >= FAR_KEY) {
        return vec4<f32>(c, 0.0, 1.0);
    }
    let taps = i32(occlusion.params.w);
    let hi = vec2<i32>(textureDimensions(src_tex)) - vec2<i32>(1);
    let sigma2 = 2.0 * (0.6 * f32(taps)) * (0.6 * f32(taps));
    var sum = c.x;
    var weight = 1.0;
    for (var k = 1; k <= taps; k = k + 1) {
        let spread = exp(-f32(k * k) / sigma2);
        let tolerance = c.y * (0.02 + 0.02 * f32(k)) + 0.01;
        for (var side = -1; side <= 1; side = side + 2) {
            let t = textureLoad(src_tex, clamp(px + dir * (k * side), vec2<i32>(0), hi), 0).rg;
            let w = spread * max(1.0 - abs(t.y - c.y) / tolerance, 0.0);
            sum += t.x * w;
            weight += w;
        }
    }
    return vec4<f32>(sum / weight, c.y, 0.0, 1.0);
}

@fragment
fn fs_blur_x(@builtin(position) pos: vec4<f32>) -> @location(0) vec4<f32> {
    return blur(pos, vec2<i32>(1, 0));
}

@fragment
fn fs_blur_y(@builtin(position) pos: vec4<f32>) -> @location(0) vec4<f32> {
    return blur(pos, vec2<i32>(0, 1));
}
