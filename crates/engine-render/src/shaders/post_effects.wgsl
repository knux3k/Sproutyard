// Post effects (REN-5, decision 0388). Appended to post.wgsl, whose group 0 (the HDR image,
// sampler, bloom settings, glow) and helpers it uses. One pass, in this fixed order:
// chromatic aberration (where the scene is read), exposure (ToneMapping, AutoExposure,
// ColorGrading), white balance, contrast and saturation, the tone curve, the lookup image,
// sharpening, vignette, grain, the player's colour filter. Each step is skipped by a flag that is the same for the whole
// draw, so the branches cost next to nothing; a step left out by the scene is never run.

struct EffectsU {
    // exposure multiplier (2^stops), contrast, saturation, lookup squares N (0 = none)
    grade: vec4<f32>,
    // white balance multipliers (rgb)
    balance: vec4<f32>,
    // vignette intensity, its falloff power, grain intensity, grain size in pixels
    look: vec4<f32>,
    // chromatic aberration (uv offset at the corner), sharpen amount, grain seed
    lens: vec4<f32>,
    flags: vec4<u32>,
    // colour filter rows (linear colour in, linear colour out)
    cvd: array<vec4<f32>, 3>,
};

@group(1) @binding(0) var<uniform> fx: EffectsU;
@group(1) @binding(1) var lut: texture_3d<f32>;
@group(1) @binding(2) var lut_samp: sampler;
// Adapted exposure in stops (r) and whether it holds a value (g), from fs_adapt.
@group(1) @binding(3) var adapted: texture_2d<f32>;

const FX_GRADE: u32 = 1u;
const FX_VIGNETTE: u32 = 2u;
const FX_GRAIN: u32 = 4u;
const FX_ABERRATION: u32 = 8u;
const FX_SHARPEN: u32 = 16u;
const FX_AUTO: u32 = 32u;
const FX_LUT: u32 = 64u;
const FX_FILTER: u32 = 128u;

fn fx_on(bit: u32) -> bool {
    return (fx.flags.x & bit) != 0u;
}

// Scene light plus glow at a pixel (clamped to the image).
fn scene_at(p: vec2<i32>) -> vec3<f32> {
    let dims = vec2<i32>(textureDimensions(src));
    let q = clamp(p, vec2<i32>(0), dims - 1);
    let uv = (vec2<f32>(q) + 0.5) / vec2<f32>(dims);
    return textureLoad(src, q, 0).rgb + textureSampleLevel(glow, samp, uv, 0.0).rgb * post.params.y;
}

// The same between pixels (bilinear), for the colour fringes.
fn scene_uv(uv: vec2<f32>) -> vec3<f32> {
    return textureSampleLevel(src, samp, uv, 0.0).rgb + textureSampleLevel(glow, samp, uv, 0.0).rgb * post.params.y;
}

fn srgb_encode(c: vec3<f32>) -> vec3<f32> {
    let lo = c * 12.92;
    let hi = 1.055 * pow(c, vec3<f32>(1.0 / 2.4)) - 0.055;
    return select(hi, lo, c <= vec3<f32>(0.0031308));
}

fn srgb_decode(c: vec3<f32>) -> vec3<f32> {
    let lo = c / 12.92;
    let hi = pow((c + 0.055) / 1.055, vec3<f32>(2.4));
    return select(hi, lo, c <= vec3<f32>(0.04045));
}

// Scene light to the displayed colour (0 to 1, linear): exposure, grading, tone curve, lookup.
fn to_display(c: vec3<f32>, exposure: f32) -> vec3<f32> {
    var x = max(c, vec3<f32>(0.0)) * exposure;
    if (fx_on(FX_GRADE)) {
        x *= fx.balance.rgb;
        // Contrast in log space around middle grey; saturation around the luminance.
        x = 0.18 * pow(max(x / 0.18, vec3<f32>(1e-7)), vec3<f32>(fx.grade.y));
        let l = luma(x);
        x = max(mix(vec3<f32>(l), x, fx.grade.z), vec3<f32>(0.0));
    }
    if (post.params.w > 0.5) {
        x = tone_curve(x);
    }
    x = clamp(x, vec3<f32>(0.0), vec3<f32>(1.0));
    if (fx_on(FX_LUT)) {
        let n = fx.grade.w;
        let coord = srgb_encode(x) * ((n - 1.0) / n) + 0.5 / n;
        x = srgb_decode(textureSampleLevel(lut, lut_samp, coord, 0.0).rgb);
    }
    return x;
}

// Exposure and the tone curve alone.
fn tone_only(c: vec3<f32>, exposure: f32) -> vec3<f32> {
    let x = max(c, vec3<f32>(0.0)) * exposure;
    if (post.params.w > 0.5) {
        return tone_curve(x);
    }
    return clamp(x, vec3<f32>(0.0), vec3<f32>(1.0));
}

// Noise from 0 to 1 per grain cell and frame (a PCG hash).
fn grain_noise(cell: vec2<u32>, seed: u32) -> f32 {
    var v = vec3<u32>(cell, seed) * 1664525u + 1013904223u;
    v.x += v.y * v.z;
    v.y += v.z * v.x;
    v.z += v.x * v.y;
    v ^= v >> vec3<u32>(16u);
    v.x += v.y * v.z;
    return f32(v.x >> 8u) / 16777216.0;
}

@fragment
fn fs_effects(in: FullOut) -> @location(0) vec4<f32> {
    let p = vec2<i32>(in.clip.xy);
    var c = scene_at(p);
    if (fx_on(FX_ABERRATION)) {
        // Red outward and blue inward along the line from the centre.
        let o = (in.uv - 0.5) * fx.lens.x;
        c = vec3<f32>(scene_uv(in.uv + o).r, c.g, scene_uv(in.uv - o).b);
    }
    var exposure = post.params.z;
    if (fx_on(FX_AUTO)) {
        exposure *= exp2(textureLoad(adapted, vec2<i32>(0), 0).r);
    }
    if (fx_on(FX_GRADE)) {
        exposure *= fx.grade.x;
    }
    var d = to_display(c, exposure);
    if (fx_on(FX_SHARPEN)) {
        // The detail is taken from the tone-mapped light only (no grading or lookup on the
        // neighbours): nearly the same edges at a fifth of the cost.
        let n = tone_only(scene_at(p + vec2<i32>(1, 0)), exposure)
            + tone_only(scene_at(p - vec2<i32>(1, 0)), exposure)
            + tone_only(scene_at(p + vec2<i32>(0, 1)), exposure)
            + tone_only(scene_at(p - vec2<i32>(0, 1)), exposure);
        let detail = tone_only(c, exposure) - n * 0.25;
        d = clamp(d + fx.lens.y * detail, vec3<f32>(0.0), vec3<f32>(1.0));
    }
    if (fx_on(FX_VIGNETTE)) {
        let dims = vec2<f32>(textureDimensions(src));
        let dist = length((in.uv - 0.5) * dims) / length(dims * 0.5);
        d *= 1.0 - fx.look.x * pow(min(dist, 1.0), fx.look.y);
    }
    if (fx_on(FX_GRAIN)) {
        let cell = vec2<u32>(floor(in.clip.xy / fx.look.w));
        let n = grain_noise(cell, bitcast<u32>(fx.lens.z)) - 0.5;
        // Added to the encoded (perceptual) value, so the grain looks as strong in the
        // shadows as in the mids; weaker in the highlights, as on film.
        let e = srgb_encode(clamp(d, vec3<f32>(0.0), vec3<f32>(1.0)));
        d = srgb_decode(clamp(e + n * 0.25 * fx.look.z * (1.0 - 0.5 * luma(e)), vec3<f32>(0.0), vec3<f32>(1.0)));
    }
    if (fx_on(FX_FILTER)) {
        // The player's colour filter (A11Y-2): last, so it sees what is drawn.
        let k = clamp(d, vec3<f32>(0.0), vec3<f32>(1.0));
        d = vec3<f32>(dot(fx.cvd[0].xyz, k), dot(fx.cvd[1].xyz, k), dot(fx.cvd[2].xyz, k));
    }
    return vec4<f32>(clamp(d, vec3<f32>(0.0), vec3<f32>(1.0)), 1.0);
}
