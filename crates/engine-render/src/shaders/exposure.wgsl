// Auto exposure (REN-5, decision 0388). `fs_meter` writes the average log2 luminance of
// each cell of a 32 by 32 grid over the HDR image; `fs_adapt` (one pixel) averages the grid,
// picks the exposure in stops that brings the average to middle grey within the scene's
// limits, and moves last frame's value toward it at the allowed speed. The result stays on
// the GPU: the composite reads it, so nothing waits for a read-back.

struct FullOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) uv: vec2<f32>,
};

@vertex
fn vs_full(@builtin(vertex_index) i: u32) -> FullOut {
    var out: FullOut;
    let p = vec2<f32>(f32((i << 1u) & 2u), f32(i & 2u)) * 2.0 - 1.0;
    out.clip = vec4<f32>(p, 0.0, 1.0);
    out.uv = vec2<f32>(p.x * 0.5 + 0.5, 0.5 - p.y * 0.5);
    return out;
}

@group(0) @binding(0) var hdr: texture_2d<f32>;
@group(0) @binding(1) var samp: sampler;

const METER: f32 = 32.0;

// Sixteen bilinear taps spread over the cell: 64 pixels of it.
@fragment
fn fs_meter(in: FullOut) -> @location(0) vec4<f32> {
    let cell = floor(in.uv * METER);
    var sum = 0.0;
    for (var k = 0; k < 16; k = k + 1) {
        let o = (vec2<f32>(f32(k & 3), f32(k >> 2u)) + 0.5) / 4.0;
        let c = textureSampleLevel(hdr, samp, (cell + o) / METER, 0.0).rgb;
        let l = dot(max(c, vec3<f32>(0.0)), vec3<f32>(0.2126, 0.7152, 0.0722));
        sum += log2(clamp(l, 1e-5, 6.0e4));
    }
    return vec4<f32>(sum / 16.0, 0.0, 0.0, 1.0);
}

struct AdaptU {
    // min stops, max stops, compensation stops, seconds since the last frame
    range: vec4<f32>,
    // stops per second when the view gets brighter, when it gets darker, start over (1)
    speed: vec4<f32>,
};

@group(1) @binding(0) var meter: texture_2d<f32>;
@group(1) @binding(1) var previous: texture_2d<f32>;
@group(1) @binding(2) var<uniform> adapt: AdaptU;

@fragment
fn fs_adapt(in: FullOut) -> @location(0) vec4<f32> {
    var sum = 0.0;
    for (var y = 0; y < 32; y = y + 1) {
        for (var x = 0; x < 32; x = x + 1) {
            sum += textureLoad(meter, vec2<i32>(x, y), 0).r;
        }
    }
    let average = sum / 1024.0;
    let target_stops = clamp(log2(0.18) - average, adapt.range.x, adapt.range.y) + adapt.range.z;
    let last = textureLoad(previous, vec2<i32>(0), 0).rg;
    if (last.g < 0.5 || adapt.speed.z > 0.5) {
        return vec4<f32>(target_stops, 1.0, 0.0, 1.0);
    }
    let delta = target_stops - last.r;
    let dt = adapt.range.w;
    // A brighter view lowers the exposure (speed.x); a darker one raises it (speed.y).
    var step = delta;
    if (delta < 0.0 && adapt.speed.x > 0.0) {
        step = max(delta, -adapt.speed.x * dt);
    }
    if (delta > 0.0 && adapt.speed.y > 0.0) {
        step = min(delta, adapt.speed.y * dt);
    }
    return vec4<f32>(last.r + step, 1.0, 0.0, 1.0);
}
