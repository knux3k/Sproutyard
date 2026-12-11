// The splash image (SHP-3, decision 0614): one quad, as large as fits the window with the
// image's own proportions, over a black clear. Drawn once, before the scene is built.

@group(0) @binding(0) var tex: texture_2d<f32>;
@group(0) @binding(1) var samp: sampler;

// Window size in pixels, set when the pipeline is made.
override SURF_W: f32 = 1.0;
override SURF_H: f32 = 1.0;

struct Out {
    @builtin(position) clip: vec4<f32>,
    @location(0) uv: vec2<f32>,
};

@vertex
fn vs_splash(@builtin(vertex_index) i: u32) -> Out {
    let c = vec2<f32>(f32(i & 1u), f32(i >> 1u));
    let dims = vec2<f32>(textureDimensions(tex));
    let a = dims.x / dims.y;
    let s = SURF_W / SURF_H;
    var half = vec2<f32>(1.0, s / a);
    if a < s {
        half = vec2<f32>(a / s, 1.0);
    }
    var out: Out;
    out.clip = vec4<f32>((c * 2.0 - 1.0) * half, 0.0, 1.0);
    out.uv = vec2<f32>(c.x, 1.0 - c.y);
    return out;
}

@fragment
fn fs_splash(in: Out) -> @location(0) vec4<f32> {
    let px = textureSample(tex, samp, in.uv);
    // Transparent parts show the black behind.
    return vec4<f32>(px.rgb * px.a, 1.0);
}
