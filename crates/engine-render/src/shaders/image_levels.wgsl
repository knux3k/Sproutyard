// Smaller levels of a game image (REN-15, decision 0596): each texel of level n is the mean of
// the two by two texels under it in level n - 1, read with `textureLoad` so 32-bit floats,
// which no sampler filters everywhere, work the same as colour. An sRGB image is read and
// written through its sRGB views, so the mean is taken in linear light.

@group(0) @binding(0) var src: texture_2d<f32>;

@vertex
fn vs(@builtin(vertex_index) i: u32) -> @builtin(position) vec4<f32> {
    let p = vec2<f32>(f32((i << 1u) & 2u), f32(i & 2u));
    return vec4<f32>(p * 2.0 - 1.0, 0.0, 1.0);
}

@fragment
fn fs(@builtin(position) pos: vec4<f32>) -> @location(0) vec4<f32> {
    // An odd side keeps its last texel in the last pair (clamped), as most tools do.
    let hi = vec2<i32>(textureDimensions(src)) - 1;
    let p = vec2<i32>(pos.xy) * 2;
    let a = textureLoad(src, min(p, hi), 0);
    let b = textureLoad(src, min(p + vec2<i32>(1, 0), hi), 0);
    let c = textureLoad(src, min(p + vec2<i32>(0, 1), hi), 0);
    let d = textureLoad(src, min(p + vec2<i32>(1, 1), hi), 0);
    return (a + b + c + d) * 0.25;
}
