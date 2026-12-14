// snippet: gradient
// cost: a few ALU operations; gradient_image one texture read
// use: gradient_3(x, a, b, c), gradient_image(t, samp, x), gradient_light(s, i)
// Written for Sproutyard (decision 0752). Gradient maps: a value from 0 to 1 picks a colour
// along a ramp, so a few chosen colours replace the lit colours (warm lights, cool shade).

// Three colours: a at 0, b at 0.5, c at 1.
fn gradient_3(x: f32, a: vec3<f32>, b: vec3<f32>, c: vec3<f32>) -> vec3<f32> {
    let t = clamp(x, 0.0, 1.0) * 2.0;
    return select(mix(b, c, t - 1.0), mix(a, b, t), t < 1.0);
}

// A ramp image read left (0) to right (1) along its middle row.
fn gradient_image(t: texture_2d<f32>, samp: sampler, x: f32) -> vec3<f32> {
    return textureSampleLevel(t, samp, vec2<f32>(clamp(x, 0.004, 0.996), 0.5), 0.0).rgb;
}

// How lit the surface is, 0 to 1: the main light with its shadow, plus the sky's and local
// lights' share, by brightness. Feed it to a ramp. Reads the lights: `surface` only.
fn gradient_light(s: ptr<function, Surface>, i: SurfaceIn) -> f32 {
    let n = (*s).normal;
    let l = main_light_direction();
    let main = main_light_color() * (max(dot(n, l), 0.0) * main_light_shadow(i.world_pos, i.normal));
    let all = main + sky_light(n) + local_light_diffuse(i.world_pos, n, i.normal);
    return clamp(dot(all, vec3<f32>(0.2126, 0.7152, 0.0722)), 0.0, 1.0);
}
