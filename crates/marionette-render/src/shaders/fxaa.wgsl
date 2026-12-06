// FXAA 3.11, quality preset (REN-2, decision 0383): one full-screen pass over the finished
// world picture of a 1x frame. It finds pixels on a luma edge, walks along the edge (up to
// 12 steps) to its two ends, and samples across the edge by how far the pixel is from the
// nearer end, plus a sub-pixel blend for thin details. Reads `src` only.

@group(0) @binding(0) var src: texture_2d<f32>;
@group(0) @binding(1) var samp: sampler;

// True when `src` holds linear colour (an sRGB format): luma is then taken from its square
// root, close to the displayed value, where the thresholds below are meant.
override SRGB: bool = true;

// Edges whose local contrast is below max(EDGE_MIN, EDGE_MAX * brightest) are left alone.
const EDGE_MIN: f32 = 0.0312;
const EDGE_MAX: f32 = 0.125;
// Strength of the sub-pixel blend (0 off, 1 soft).
const SUBPIX: f32 = 0.75;
const STEPS: u32 = 12u;

struct FullOut {
    @builtin(position) clip: vec4<f32>,
};

@vertex
fn vs_full(@builtin(vertex_index) i: u32) -> FullOut {
    var out: FullOut;
    let p = vec2<f32>(f32((i << 1u) & 2u), f32(i & 2u)) * 2.0 - 1.0;
    out.clip = vec4<f32>(p, 0.0, 1.0);
    return out;
}

// Step length along the edge, in pixels, for each search step.
fn step_size(i: u32) -> f32 {
    switch i {
        case 0u, 1u, 2u, 3u, 4u: { return 1.0; }
        case 5u: { return 1.5; }
        case 6u, 7u, 8u, 9u: { return 2.0; }
        case 10u: { return 4.0; }
        default: { return 8.0; }
    }
}

fn luma(c: vec3<f32>) -> f32 {
    var g = c;
    if (SRGB) {
        g = sqrt(max(c, vec3<f32>(0.0)));
    }
    return dot(g, vec3<f32>(0.299, 0.587, 0.114));
}

fn luma_at(uv: vec2<f32>) -> f32 {
    return luma(textureSampleLevel(src, samp, uv, 0.0).rgb);
}

@fragment
fn fs_fxaa(in: FullOut) -> @location(0) vec4<f32> {
    let texel = 1.0 / vec2<f32>(textureDimensions(src));
    let uv = in.clip.xy * texel;
    let center = textureSampleLevel(src, samp, uv, 0.0);
    let lc = luma(center.rgb);
    // "Down" is -y in texture space; the method is symmetric, only the naming follows it.
    let ld = luma_at(uv + vec2<f32>(0.0, -texel.y));
    let lu = luma_at(uv + vec2<f32>(0.0, texel.y));
    let ll = luma_at(uv + vec2<f32>(-texel.x, 0.0));
    let lr = luma_at(uv + vec2<f32>(texel.x, 0.0));
    let lmin = min(lc, min(min(ld, lu), min(ll, lr)));
    let lmax = max(lc, max(max(ld, lu), max(ll, lr)));
    let range = lmax - lmin;
    if (range < max(EDGE_MIN, lmax * EDGE_MAX)) {
        return center;
    }
    let ldl = luma_at(uv + vec2<f32>(-texel.x, -texel.y));
    let lur = luma_at(uv + vec2<f32>(texel.x, texel.y));
    let lul = luma_at(uv + vec2<f32>(-texel.x, texel.y));
    let ldr = luma_at(uv + vec2<f32>(texel.x, -texel.y));
    let l_down_up = ld + lu;
    let l_left_right = ll + lr;
    let l_left_corners = ldl + lul;
    let l_down_corners = ldl + ldr;
    let l_right_corners = ldr + lur;
    let l_up_corners = lur + lul;
    let edge_h = abs(-2.0 * ll + l_left_corners) + abs(-2.0 * lc + l_down_up) * 2.0
        + abs(-2.0 * lr + l_right_corners);
    let edge_v = abs(-2.0 * lu + l_up_corners) + abs(-2.0 * lc + l_left_right) * 2.0
        + abs(-2.0 * ld + l_down_corners);
    let horizontal = edge_h >= edge_v;
    // The two neighbours across the edge, and which side is steeper.
    let l1 = select(ll, ld, horizontal);
    let l2 = select(lr, lu, horizontal);
    let g1 = l1 - lc;
    let g2 = l2 - lc;
    let first_steeper = abs(g1) >= abs(g2);
    let gradient = 0.25 * max(abs(g1), abs(g2));
    var step = select(texel.x, texel.y, horizontal);
    var local_average = 0.5 * (l2 + lc);
    if (first_steeper) {
        step = -step;
        local_average = 0.5 * (l1 + lc);
    }
    // Start half a pixel across, on the edge itself, and walk both ways along it.
    var edge_uv = uv;
    if (horizontal) {
        edge_uv.y += step * 0.5;
    } else {
        edge_uv.x += step * 0.5;
    }
    let along = select(vec2<f32>(0.0, texel.y), vec2<f32>(texel.x, 0.0), horizontal);
    var uv1 = edge_uv - along;
    var uv2 = edge_uv + along;
    var end1 = luma_at(uv1) - local_average;
    var end2 = luma_at(uv2) - local_average;
    var done1 = abs(end1) >= gradient;
    var done2 = abs(end2) >= gradient;
    if (!done1) {
        uv1 -= along;
    }
    if (!done2) {
        uv2 += along;
    }
    for (var i = 2u; i < STEPS && !(done1 && done2); i = i + 1u) {
        if (!done1) {
            end1 = luma_at(uv1) - local_average;
            done1 = abs(end1) >= gradient;
        }
        if (!done2) {
            end2 = luma_at(uv2) - local_average;
            done2 = abs(end2) >= gradient;
        }
        if (!done1) {
            uv1 -= along * step_size(i);
        }
        if (!done2) {
            uv2 += along * step_size(i);
        }
    }
    let d1 = select(uv.y - uv1.y, uv.x - uv1.x, horizontal);
    let d2 = select(uv2.y - uv.y, uv2.x - uv.x, horizontal);
    let toward1 = d1 < d2;
    let nearest = min(d1, d2);
    let pixel_offset = -nearest / (d1 + d2) + 0.5;
    // Only move when the luma at the nearer end varies the way the centre does.
    let centre_smaller = lc < local_average;
    let good = (select(end2, end1, toward1) < 0.0) != centre_smaller;
    var offset = select(0.0, pixel_offset, good);
    // Sub-pixel blend: how far the centre is from the 3x3 average, eased.
    let average = (2.0 * (l_down_up + l_left_right) + l_left_corners + l_right_corners) / 12.0;
    let s1 = clamp(abs(average - lc) / range, 0.0, 1.0);
    let s2 = (-2.0 * s1 + 3.0) * s1 * s1;
    offset = max(offset, s2 * s2 * SUBPIX);
    var out_uv = uv;
    if (horizontal) {
        out_uv.y += offset * step;
    } else {
        out_uv.x += offset * step;
    }
    return textureSampleLevel(src, samp, out_uv, 0.0);
}
