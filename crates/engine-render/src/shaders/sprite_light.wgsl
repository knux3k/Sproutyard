// Lit sprites (TWO-3, decisions 0444 and 0445): the sprite shader, times the ambient level
// plus every 2D light whose grid cell holds the pixel. Shadows come from one polar row per
// light, filled on the CPU (`light2d.rs`). The light loop runs over storage buffers, not
// uniform arrays, so shader compilers keep it a loop (Windows start-up, REN-16).

struct ViewU {
    view_proj: mat4x4<f32>,
    eye: vec4<f32>,
};

struct Params {
    // rgb ambient, a: how far light goes into an occluder.
    ambient: vec4<f32>,
    // origin x, y; one over a cell's size x, y.
    grid: vec4<f32>,
    // lights, bins per shadow row, grid columns, grid rows.
    counts: vec4<u32>,
};

struct Light {
    // x, y, radius, falloff.
    place: vec4<f32>,
    // rgb times intensity; a: shadow row, or -1.
    color: vec4<f32>,
};

@group(0) @binding(0) var<uniform> view: ViewU;
@group(1) @binding(0) var tex: texture_2d<f32>;
@group(1) @binding(1) var samp: sampler;
@group(2) @binding(0) var<uniform> params: Params;
@group(2) @binding(1) var<storage, read> lights: array<Light>;
@group(2) @binding(2) var<storage, read> shadow: array<f32>;
@group(2) @binding(3) var<storage, read> cells: array<vec2<u32>>;
@group(2) @binding(4) var<storage, read> lists: array<u32>;
@group(3) @binding(0) var normal_tex: texture_2d<f32>;
@group(3) @binding(1) var normal_samp: sampler;

struct VsIn {
    @location(0) position: vec3<f32>,
    @location(1) uv: vec2<f32>,
    @location(2) color: vec4<f32>,
};

struct VsOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) uv: vec2<f32>,
    @location(1) color: vec4<f32>,
    @location(2) world: vec2<f32>,
};

@vertex
fn vs_main(in: VsIn) -> VsOut {
    var out: VsOut;
    out.clip = view.view_proj * vec4<f32>(in.position, 1.0);
    out.uv = in.uv;
    out.color = in.color;
    out.world = in.position.xy;
    return out;
}

const PI: f32 = 3.14159265;

// 1 where the light at `row` reaches `dist` along angle `a`, 0 in shadow; blended between the
// two nearest directions so edges are smooth.
fn lit_by(row: u32, a: f32, dist: f32) -> f32 {
    let bins = params.counts.y;
    let f = (a + PI) / (2.0 * PI) * f32(bins) - 0.5;
    let b0 = floor(f);
    let t = f - b0;
    let i0 = u32(i32(b0) + i32(bins)) % bins;
    let i1 = (i0 + 1u) % bins;
    let reach = dist - params.ambient.a;
    let v0 = select(0.0, 1.0, reach <= shadow[row * bins + i0]);
    let v1 = select(0.0, 1.0, reach <= shadow[row * bins + i1]);
    return mix(v0, v1, t);
}

@fragment
fn fs_main(in: VsOut) -> @location(0) vec4<f32> {
    let base = textureSample(tex, samp, in.uv) * in.color;
    let nm = textureSample(normal_tex, normal_samp, in.uv);
    // A normal map has alpha; the stand-in without one has none and shades flat.
    let has_normal = nm.a > 0.5;
    let n = normalize(nm.xyz * 2.0 - 1.0);
    var light = params.ambient.rgb;
    let cols = params.counts.z;
    let rows = params.counts.w;
    let c = (in.world - params.grid.xy) * params.grid.zw;
    if (cols > 0u && c.x >= 0.0 && c.y >= 0.0 && u32(c.x) < cols && u32(c.y) < rows) {
        let cell = cells[u32(c.y) * cols + u32(c.x)];
        for (var k = 0u; k < cell.y; k = k + 1u) {
            let l = lights[lists[cell.x + k]];
            let d = in.world - l.place.xy;
            let dist = length(d);
            if (dist >= l.place.z) {
                continue;
            }
            var amount = pow(1.0 - dist / l.place.z, l.place.w);
            if (l.color.a >= 0.0) {
                amount = amount * lit_by(u32(l.color.a), atan2(d.y, d.x), dist);
            }
            if (has_normal) {
                // The light stands a quarter of its radius above the plane.
                let to_light = normalize(vec3<f32>(-d, l.place.z * 0.25));
                amount = amount * max(dot(n, to_light), 0.0);
            }
            light = light + l.color.rgb * amount;
        }
    }
    return vec4<f32>(base.rgb * light, base.a);
}
