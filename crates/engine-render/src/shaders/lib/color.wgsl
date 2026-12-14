// snippet: color
// cost: a few ALU operations per call, no texture reads
// use: color_luma(c), color_to_linear(c), color_to_srgb(c), color_hsv(c), color_from_hsv(h), color_saturate(c, k), color_palette(t, a, b, f, p)
// Written for Sproutyard (decision 0751). Colours are linear RGB unless a name says sRGB.

// Brightness of a linear colour as the eye weighs it (Rec. 709 weights).
fn color_luma(c: vec3<f32>) -> f32 {
    return dot(c, vec3<f32>(0.2126, 0.7152, 0.0722));
}

// sRGB-encoded values (as stored in an 8-bit image) to linear light, the exact curve.
fn color_to_linear(c: vec3<f32>) -> vec3<f32> {
    let low = c / 12.92;
    let high = pow((c + vec3<f32>(0.055)) / 1.055, vec3<f32>(2.4));
    return select(high, low, c <= vec3<f32>(0.04045));
}

// Linear light to sRGB-encoded values, the exact curve.
fn color_to_srgb(c: vec3<f32>) -> vec3<f32> {
    let k = max(c, vec3<f32>(0.0));
    let low = k * 12.92;
    let high = 1.055 * pow(k, vec3<f32>(1.0 / 2.4)) - vec3<f32>(0.055);
    return select(high, low, k <= vec3<f32>(0.0031308));
}

// RGB to hue, saturation, value (hue 0 to 1 round the wheel).
fn color_hsv(c: vec3<f32>) -> vec3<f32> {
    let hi = max(c.r, max(c.g, c.b));
    let lo = min(c.r, min(c.g, c.b));
    let d = hi - lo;
    var h = 0.0;
    if d > 0.0 {
        if hi == c.r {
            h = (c.g - c.b) / d;
        } else if hi == c.g {
            h = 2.0 + (c.b - c.r) / d;
        } else {
            h = 4.0 + (c.r - c.g) / d;
        }
        h = fract(h / 6.0 + 1.0);
    }
    let s = select(0.0, d / hi, hi > 0.0);
    return vec3<f32>(h, s, hi);
}

// Hue, saturation, value back to RGB.
fn color_from_hsv(hsv: vec3<f32>) -> vec3<f32> {
    let k = vec3<f32>(0.0, 2.0 / 3.0, 1.0 / 3.0);
    let wheel = clamp(abs(fract(vec3<f32>(hsv.x) + k) * 6.0 - vec3<f32>(3.0)) - vec3<f32>(1.0), vec3<f32>(0.0), vec3<f32>(1.0));
    return hsv.z * mix(vec3<f32>(1.0), wheel, hsv.y);
}

// k = 0 grey, 1 unchanged, above 1 more saturated.
fn color_saturate(c: vec3<f32>, k: f32) -> vec3<f32> {
    return max(mix(vec3<f32>(color_luma(c)), c, k), vec3<f32>(0.0));
}

// A smooth palette from four colours: a + b * cos(2 pi (f t + p)), per channel.
fn color_palette(t: f32, a: vec3<f32>, b: vec3<f32>, f: vec3<f32>, p: vec3<f32>) -> vec3<f32> {
    return a + b * cos(6.2831853 * (f * t + p));
}
