// Screen text in real fonts (decision 0521): quads in screen pixels sampling a one-channel
// distance-field atlas. 0.5 in the field is the letter's outline; `edge` below 0.5 draws a
// wider shape (outlines, and shadows of outlined text).

struct ViewU {
    view_proj: mat4x4<f32>,
    eye: vec4<f32>,
};

@group(0) @binding(0) var<uniform> view: ViewU;
@group(1) @binding(0) var atlas: texture_2d<f32>;
@group(1) @binding(1) var samp: sampler;

struct VsIn {
    @location(0) position: vec2<f32>,
    @location(1) texel: vec2<f32>,
    @location(2) color: vec4<f32>,
    @location(3) edge: f32,
};

struct VsOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) texel: vec2<f32>,
    @location(1) color: vec4<f32>,
    @location(2) edge: f32,
};

@vertex
fn vs_main(in: VsIn) -> VsOut {
    var out: VsOut;
    out.clip = view.view_proj * vec4<f32>(in.position, 0.0, 1.0);
    out.texel = in.texel;
    out.color = in.color;
    out.edge = in.edge;
    return out;
}

@fragment
fn fs_main(in: VsOut) -> @location(0) vec4<f32> {
    let size = vec2<f32>(textureDimensions(atlas));
    let d = textureSample(atlas, samp, in.texel / size).r;
    // One screen pixel of anti-aliasing at any text size: the field's change per pixel.
    let w = max(fwidth(d), 1e-4);
    let a = clamp((d - in.edge) / w + 0.5, 0.0, 1.0);
    return vec4<f32>(in.color.rgb, in.color.a * a);
}
