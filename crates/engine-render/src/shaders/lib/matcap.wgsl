// snippet: matcap
// cost: one texture read per pixel
// use: matcap_uv(n, v), matcap_color(t, samp, n, v), matcap_surface(s, i, t, samp, strength)
// Written for Sproutyard (decision 0752). A lit-sphere image stands in for the lights:
// sculpt, clay, chrome or painted looks at the cost of one read. Pass an image slot and
// `game_samp`, for example `matcap_surface(s, i, tex1, game_samp, 1.0)`.

// Where on the matcap image the normal `n` falls, seen from direction `v` (toward the eye).
fn matcap_uv(n: vec3<f32>, v: vec3<f32>) -> vec2<f32> {
    let up = select(vec3<f32>(0.0, 1.0, 0.0), vec3<f32>(0.0, 0.0, -1.0), abs(v.y) > 0.999);
    let x = normalize(cross(up, v));
    let y = cross(v, x);
    return vec2<f32>(dot(n, x), -dot(n, y)) * 0.49 + vec2<f32>(0.5);
}

fn matcap_color(t: texture_2d<f32>, samp: sampler, n: vec3<f32>, v: vec3<f32>) -> vec3<f32> {
    return textureSampleLevel(t, samp, matcap_uv(n, v), 0.0).rgb;
}

// The surface's colour times the matcap, unlit; strength 0 leaves the engine's lighting, 1
// is the matcap alone.
fn matcap_surface(s: ptr<function, Surface>, i: SurfaceIn, t: texture_2d<f32>, samp: sampler, strength: f32) {
    let v = normalize(i.eye - i.world_pos);
    let k = clamp(strength, 0.0, 1.0);
    if (k <= 0.0) {
        return;
    }
    // The engine's light is not known here: blend toward the matcap look by `k` on the colour.
    let painted = (*s).base_color.rgb * matcap_color(t, samp, (*s).normal, v) * 2.0;
    (*s).base_color = vec4<f32>(mix((*s).base_color.rgb, painted, k), (*s).base_color.a);
    (*s).unlit = select((*s).unlit, 1.0, k >= 0.5);
}
