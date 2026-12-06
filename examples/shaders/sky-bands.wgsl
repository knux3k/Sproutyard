// A game sky (decision 0394): painted bands from the horizon up, a soft sun with a ring, and
// slow clouds. `Sky { kind: "Shader", shader: "shaders/sky-bands.wgsl" }` draws it behind the
// scene; the engine adds fog and tone mapping. `sky_atmosphere`, `sky_gradient` and
// `sky_stars` are there to build on as well.

fn sky(i: SkyIn) -> vec3<f32> {
    let up = clamp(i.dir.y, -1.0, 1.0);
    // Four flat bands, a painted sunset.
    let bands = array<vec3<f32>, 4>(
        vec3<f32>(1.0, 0.62, 0.42),
        vec3<f32>(0.92, 0.45, 0.48),
        vec3<f32>(0.55, 0.36, 0.62),
        vec3<f32>(0.22, 0.24, 0.52),
    );
    let k = u32(clamp(floor(pow(max(up, 0.0), 0.6) * 4.0), 0.0, 3.0));
    var c = bands[k];
    if (up < 0.0) {
        c = vec3<f32>(0.25, 0.2, 0.3);
    }
    // Clouds: streaks that drift with game time.
    let streak = sin(i.dir.x * 9.0 + i.time * 0.05) * sin(i.dir.z * 7.0 + up * 20.0);
    c = mix(c, vec3<f32>(1.0, 0.85, 0.8), step(0.82, streak) * step(0.05, up) * 0.5);
    // A sun with a ring around it, in the light's own color.
    let s = dot(i.dir, i.sun);
    let warm = normalize(i.sun_color + vec3<f32>(1e-4));
    c = c + warm * (smoothstep(0.9990, 0.9994, s) * 3.0 + smoothstep(0.985, 0.99, s) * (1.0 - smoothstep(0.99, 0.995, s)) * 0.6);
    return c;
}
