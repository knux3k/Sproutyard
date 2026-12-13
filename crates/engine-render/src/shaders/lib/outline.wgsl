// snippet: outline
// cost: one extra draw of the model (its back faces) with a trivial surface
// use: outline_push(v, width), outline_push_far(v, width, near), outline_color(s, color)
// Written for Sproutyard (decision 0752). An inverted-hull outline: draw the same model a
// second time with a shader that has `// @cull front`, pushes the hull out in `vertex` and
// paints it flat in `surface`; the model's own front hides the hull's inside.

// Pushes the vertex `width` metres out along its normal.
fn outline_push(v: ptr<function, Vertex>, width: f32) {
    (*v).position += normalize((*v).normal) * width;
}

// The same, but the width grows with distance past `near` metres from the camera, so the
// line keeps about the same thickness on screen far away.
fn outline_push_far(v: ptr<function, Vertex>, width: f32, near: f32) {
    let d = distance(view.eye.xyz, (*v).position);
    (*v).position += normalize((*v).normal) * (width * max(d / max(near, 1e-3), 1.0));
}

// Paints the hull one flat colour, untouched by light (fog and tone mapping still apply).
fn outline_color(s: ptr<function, Surface>, color: vec3<f32>) {
    (*s).base_color = vec4<f32>(color, 1.0);
    (*s).emissive = vec3<f32>(0.0);
    (*s).unlit = 1.0;
}
