// Depth of field (REN-6, decision 0390). Three full-screen passes over one view's scene light,
// run after its world is drawn and before bloom and the effects read the HDR image:
//
// 1. `fs_prepare` (half size): the average colour of each 2 by 2 block and its signed blur
//    radius in full-size pixels (negative nearer than the focus, positive farther). The
//    nearest of the four wins, so a blurred foreground reaches its full outline.
// 2. `fs_gather` (half size, two outputs): a disc of samples around each texel. A sample
//    counts only where its own blur reaches this texel (a scatter written as a gather). Far
//    samples go to the far field; samples in focus or near never do, so a sharp subject does
//    not leak into the blurred background behind it. Near samples go to the near field with
//    how much of the texel they cover: a blurred foreground spreads over what is behind it.
//    Both outputs are premultiplied (rgb times coverage, coverage), so bilinear upsampling
//    does not darken their edges.
// 3. `fs_composite` (full size, into the HDR image): the sharp image, the far field blended
//    in by the pixel's own blur, then the near field over both.
//
// `DEPTH_TYPE` is replaced by the depth texture type of the renderer's sample count.

struct ViewU {
    view_proj: mat4x4<f32>,
    eye: vec4<f32>,
    inv_view_proj: mat4x4<f32>,
    cluster: vec4<f32>,
    viewport: vec4<f32>,
};

struct LensU {
    // focus distance (m), aperture and max blur in pixels of this image, unused
    lens: vec4<f32>,
    // full image width, height, 1 / width, 1 / height
    size: vec4<f32>,
};

const SAMPLES: u32 = 48u;
const GOLDEN_ANGLE: f32 = 2.3999632;
const TAU: f32 = 6.2831853;
// Distance of the sky and of anything at the far plane: blurs by the full aperture.
const FAR: f32 = 1e9;

@group(0) @binding(0) var<uniform> view: ViewU;
@group(1) @binding(0) var<uniform> u: LensU;
@group(1) @binding(1) var depth_tex: DEPTH_TYPE;
@group(1) @binding(2) var tex_a: texture_2d<f32>;
@group(1) @binding(3) var tex_b: texture_2d<f32>;
@group(1) @binding(4) var tex_c: texture_2d<f32>;
@group(1) @binding(5) var samp: sampler;

@vertex
fn vs_full(@builtin(vertex_index) i: u32) -> @builtin(position) vec4<f32> {
    let uv = vec2<f32>(f32((i << 1u) & 2u), f32(i & 2u));
    return vec4<f32>(uv * 2.0 - 1.0, 0.0, 1.0);
}

fn full_size() -> vec2<i32> {
    return vec2<i32>(u.size.xy);
}

// Distance along the camera's view of what full-size pixel `px` sees. The depth row of the
// view-projection is a multiple of the view direction for perspective, off-axis (headset eye)
// and orthographic cameras alike.
fn distance_at(px: vec2<i32>) -> f32 {
    let d = textureLoad(depth_tex, px, 0);
    if (d >= 1.0) {
        return FAR;
    }
    let uv = (vec2<f32>(px) + 0.5) * u.size.zw;
    let p = view.inv_view_proj * vec4<f32>(uv.x * 2.0 - 1.0, 1.0 - uv.y * 2.0, d, 1.0);
    let fwd = normalize(vec3<f32>(view.view_proj[0].z, view.view_proj[1].z, view.view_proj[2].z));
    return abs(dot(p.xyz / p.w - view.eye.xyz, fwd));
}

// Signed blur radius in full-size pixels (`DepthOfField::blur_at` in engine-core).
fn coc(distance: f32) -> f32 {
    let r = u.lens.y * (1.0 - u.lens.x / max(distance, 1e-4));
    return clamp(r, -u.lens.z, u.lens.z);
}

@fragment
fn fs_prepare(@builtin(position) pos: vec4<f32>) -> @location(0) vec4<f32> {
    let base = vec2<i32>(pos.xy) * 2;
    let last = full_size() - 1;
    var color = vec3<f32>(0.0);
    var nearest = 1e9;
    for (var k = 0; k < 4; k++) {
        let px = min(base + vec2<i32>(k & 1, k >> 1u), last);
        color += textureLoad(tex_a, px, 0).rgb;
        nearest = min(nearest, coc(distance_at(px)));
    }
    return vec4<f32>(color * 0.25, nearest);
}

// A fixed per-pixel angle (interleaved gradient noise): wide discs show fine grain, not rings,
// and the same frame always gives the same image.
fn rotation(p: vec2<f32>) -> f32 {
    return fract(52.982919 * fract(dot(p, vec2<f32>(0.06711056, 0.00583715)))) * TAU;
}

struct Fields {
    @location(0) far: vec4<f32>,
    @location(1) near: vec4<f32>,
};

@fragment
fn fs_gather(@builtin(position) pos: vec4<f32>) -> Fields {
    let h = vec2<i32>(pos.xy);
    let dims = vec2<i32>(textureDimensions(tex_a));
    let center = textureLoad(tex_a, h, 0);
    // Radii in half-size texels.
    let reach = u.lens.z * 0.5;
    var far_sum = vec3<f32>(0.0);
    var far_w = 0.0;
    var near_sum = vec3<f32>(0.0);
    var near_w = 0.0;
    var near_cover = 0.0;
    let turn = rotation(pos.xy);
    for (var i = 0u; i < SAMPLES; i++) {
        let fi = f32(i);
        let a = fi * GOLDEN_ANGLE + turn;
        let dist = sqrt((fi + 0.5) / f32(SAMPLES)) * reach;
        let q = clamp(h + vec2<i32>(round(vec2<f32>(cos(a), sin(a)) * dist)), vec2<i32>(0), dims - 1);
        let s = textureLoad(tex_a, q, 0);
        let r = abs(s.a) * 0.5;
        // How much of this texel the sample's blur disc covers, with a one-texel soft edge.
        let cover = clamp(r - dist + 1.0, 0.0, 1.0);
        // A small disc spreads its light over few texels: weight by the inverse of its area.
        let w = cover / max(r * r, 1.0);
        if (s.a > 0.0) {
            // Only samples that are blurred themselves: a sharp subject's colour never
            // reaches the background around it.
            let f = w * smoothstep(0.5, 1.0, s.a);
            far_sum += s.rgb * f;
            far_w += f;
        } else {
            // A near sample blurred by less than about a full-size pixel stays in the sharp image.
            let n = w * smoothstep(0.5, 1.5, -s.a);
            near_sum += s.rgb * n;
            near_w += n;
        }
    }
    var out: Fields;
    // Coverage of the near field: each hit stands for its disc's area out of the whole disc.
    let alpha = clamp(near_w * max(reach * reach, 1.0) / f32(SAMPLES), 0.0, 1.0);
    out.near = vec4<f32>(near_sum / max(near_w, 1e-6) * alpha, alpha);
    let has_far = select(0.0, 1.0, far_w > 0.0);
    out.far = vec4<f32>(far_sum / max(far_w, 1e-6) * has_far, has_far);
    return out;
}

@fragment
fn fs_composite(@builtin(position) pos: vec4<f32>) -> @location(0) vec4<f32> {
    let px = vec2<i32>(pos.xy);
    let sharp = textureLoad(tex_a, px, 0).rgb;
    let c = coc(distance_at(px));
    let uv = pos.xy * u.size.zw;
    let far = textureSampleLevel(tex_b, samp, uv, 0.0);
    let near = textureSampleLevel(tex_c, samp, uv, 0.0);
    let m = smoothstep(0.5, 1.5, c) * far.a;
    var color = mix(sharp, far.rgb / max(far.a, 1e-4), m);
    color = color * (1.0 - near.a) + near.rgb;
    return vec4<f32>(color, 1.0);
}
