// Post shader example (decision 0389, docs/ai/SHADERS.md "Post shaders"): dark outlines
// where the depth jumps, as in an inked drawing. Params: 0 strength (0 to 1), 1 the relative
// jump in distance that starts a line (0.05 is 5%), 2 and 3 the camera's near and far planes
// (to turn depth into distance).
// Distance from the camera, at most a tenth of the far plane: far ground and sky get no
// line between them.
fn distance_at(p: vec2<i32>) -> f32 {
    let near = post_params.values[0].z;
    let far = post_params.values[0].w;
    return min(near * far / (far - scene_depth(p) * (far - near)), 0.1 * far);
}

fn post(i: PostIn) -> vec3<f32> {
    let p = vec2<i32>(i.pixel);
    let d = distance_at(p);
    let around = distance_at(p + vec2<i32>(1, 0)) + distance_at(p - vec2<i32>(1, 0))
        + distance_at(p + vec2<i32>(0, 1)) + distance_at(p - vec2<i32>(0, 1));
    let jump = abs(around - 4.0 * d) / d;
    let start = post_params.values[0].y;
    let line = smoothstep(start, start * 2.0, jump) * post_params.values[0].x;
    return i.color * (1.0 - line);
}
