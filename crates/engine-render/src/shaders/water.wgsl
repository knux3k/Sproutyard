// Water (WLD-5, decision 0433). Appended after see_through.wgsl, for the same pipelines:
// fs_see_through lights a water draw with water_normal and hands it to water_pixel.
//
// - water_normal: four moving waves of different direction and length bend the normal
//   (game time from ViewU.eye.w, so a tick draws the same everywhere); waves shorter than
//   about four pixels fade out, so far water does not shimmer.
// - water_pixel: what is below, from the colour copy at a position bent by the wave normal,
//   seen through as many metres of water as the view ray travels in it (from the depth
//   copy): light falls off as exp(-metres / clarity), tinted by `shallow`, and `deep`, lit
//   by the sun and the ambient light, fills in what is lost. A Fresnel weight puts the lit
//   surface (reflections; the sky's colours when there is no environment or probe) over
//   it, and foam shows within `foam` metres of geometry below.

// Directions and relative lengths of the four waves (lengths fall by about the golden ratio,
// so their crests do not line up into a visible repeat).
const WATER_DIRS = array<vec2<f32>, 4>(
    vec2<f32>(0.8, 0.6),
    vec2<f32>(-0.6, 0.8),
    vec2<f32>(0.97, -0.243),
    vec2<f32>(-0.351, -0.936),
);
const WATER_LENGTHS = array<f32, 4>(1.0, 0.618, 0.382, 0.236);

// The slope (d height / dx, d height / dz) of the waves at `p` (world x, z), with pixels
// `footprint` metres across.
fn water_slope(p: vec2<f32>, st: SeeThroughU, footprint: f32) -> vec2<f32> {
    let t = view.eye.w;
    var s = vec2<f32>(0.0);
    for (var i = 0; i < 4; i = i + 1) {
        let length_m = st.water_c.y * WATER_LENGTHS[i];
        let k = 6.2831853 / length_m;
        // Shorter waves travel slower, as on deep water (speed grows with the square root
        // of the length).
        let speed = st.water_c.z * sqrt(WATER_LENGTHS[i]);
        let phase = k * (dot(WATER_DIRS[i], p) - speed * t);
        let keep = clamp(1.0 - footprint * 4.0 / length_m, 0.0, 1.0);
        s += WATER_DIRS[i] * (cos(phase) * 0.12 * keep);
    }
    return s * st.water_c.x;
}

// The normal a draw is lit with: bent by the waves for water, `in.normal` for any other
// surface. The waves bend the surface's own normal in world x and z, so they suit a
// surface that faces up.
fn water_normal(in: VsOut, st: SeeThroughU) -> vec3<f32> {
    if (st.water_c.w < 0.5 || st.water_c.x <= 0.0) {
        return in.normal;
    }
    let distance = length(view.eye.xyz - in.world_pos);
    // Metres a pixel covers at this distance (about; the vertical field of view).
    let footprint = distance * 2.0 * view.viewport.w / max(abs(view_proj_y_scale()), 1e-4);
    let s = water_slope(in.world_pos.xz, st, footprint);
    return normalize(normalize(in.normal) + vec3<f32>(-s.x, 0.0, -s.y));
}

// The projection's vertical scale (1 / tan(half the vertical field of view)), from the
// combined matrix: the length of its second row's x, y, z.
fn view_proj_y_scale() -> f32 {
    let m = view.view_proj;
    return length(vec3<f32>(m[0].y, m[1].y, m[2].y));
}

// Light that reaches a point in the water, from the first sun and the ambient term.
fn water_light(n: vec3<f32>) -> vec3<f32> {
    var light = lights.ambient.rgb;
    if (lights.count.x > 0u) {
        light += lights.radiance[0].rgb * max(dot(n, -normalize(lights.direction[0].xyz)), 0.0);
    }
    return light;
}

// `in` carries the wave normal, `still` the surface's own.
fn water_pixel(in: VsOut, front: bool, st: SeeThroughU, surface: vec4<f32>, still_normal: vec3<f32>) -> vec4<f32> {
    let to_eye = view.eye.xyz - in.world_pos;
    let distance = max(length(to_eye), 1e-6);
    let v = to_eye / distance;
    var n = normalize(in.normal);
    var still = normalize(still_normal);
    if (!front) {
        n = -n;
        still = -still;
    }
    let dims = vec2<f32>(textureDimensions(scene_color));
    let here = in.clip.xy / dims;
    let straight = -v;
    let ior = max(st.bend.x, 1.0);
    // Metres the straight ray travels in the water before it meets the scene.
    let path_here = max(st_scene_distance(here) - distance, 0.0);
    let n_dot_v = clamp(dot(n, v), 0.0, 1.0);
    // Schlick's Fresnel for water (normal-incidence reflectance 0.02).
    var fresnel = 0.02 + 0.98 * pow(1.0 - n_dot_v, 5.0);
    if (!front) {
        // From below: past the critical angle all light is reflected back into the water.
        let out_ray = refract(straight, n, ior);
        if (dot(out_ray, out_ray) <= 0.0) {
            fresnel = 1.0;
        }
        let bent_uv = st_bent_uv(in.world_pos, refract(straight, still, ior), out_ray, here, min(path_here, 4.0));
        let above = textureSampleLevel(scene_color, scene_samp, bent_uv, 0.0).rgb * st.water_a.rgb;
        let deep = finish(st.water_b.rgb * water_light(vec3<f32>(0.0, 1.0, 0.0)), -to_eye, distance, 1.0).rgb;
        return vec4<f32>(mix(above, deep, fresnel), 1.0);
    }
    // What is below, looked up where the ray bent by the waves meets it: moved by how much
    // the waves bend it more than the still surface would, so still water shows what is
    // below in place (a screen-space copy cannot move it consistently past objects), and
    // straight where the move lands on something in front of the surface.
    let bent = refract(straight, n, 1.0 / ior);
    let bent_still = refract(straight, still, 1.0 / ior);
    var uv = here;
    if (dot(bent, bent) > 0.0 && dot(bent_still, bent_still) > 0.0) {
        let moved = st_bent_uv(in.world_pos, bent_still, bent, here, min(path_here, 4.0));
        if (st_scene_distance(moved) > distance) {
            uv = moved;
        }
    }
    let behind = textureSampleLevel(scene_color, scene_samp, uv, 0.0).rgb;
    let path = max(st_scene_distance(uv) - distance, 0.0);
    let clarity = max(st.water_a.w, 0.01);
    let travelled = min(path / clarity, 16.0);
    let through = behind * pow(max(st.water_a.rgb, vec3<f32>(1e-4)), vec3<f32>(travelled));
    // Deep water's own colour: light scattered back up, fogged at the surface's distance.
    let deep = finish(st.water_b.rgb * water_light(vec3<f32>(0.0, 1.0, 0.0)), -to_eye, distance, 1.0).rgb;
    let body = mix(deep, through, exp(-travelled));
    // The lit surface (dark base colour, so mostly reflection) over the body.
    var color = body * (1.0 - fresnel) + surface.rgb;
    // Without an environment or probes the lit surface reflects only a little flat ambient
    // light, with no Fresnel: water reflects the sky colours itself, strongest at grazing
    // angles.
    if ((lights.count.z & (FLAG_ENV | FLAG_PROBES)) == 0u) {
        let r = reflect(-v, n);
        var sky = lights.ambient.rgb;
        if ((lights.count.z & FLAG_SKY) != 0u) {
            sky = mix(lights.ground.rgb, lights.ambient.rgb, clamp(r.y, 0.0, 1.0) * 0.5 + 0.5);
        }
        color += fresnel * finish(sky, -to_eye, distance, 1.0).rgb;
    }
    // Foam within `foam` metres (straight down) of geometry, broken by a moving pattern.
    if (st.water_b.w > 0.0) {
        let up = max(abs(dot(normalize(in.normal), v)), 0.05);
        let near = 1.0 - clamp(path_here * up / st.water_b.w, 0.0, 1.0);
        let p = in.world_pos.xz * 3.0;
        let t = view.eye.w * 0.7;
        let pattern = 0.5 + 0.25 * (sin(p.x + t + sin(p.y * 1.3)) + sin(p.y * 1.7 - t * 0.8 + sin(p.x * 0.9)));
        let amount = clamp(near * 1.6 - (1.0 - pattern) * 0.8, 0.0, 1.0) * near;
        let foam = finish(vec3<f32>(0.9) * water_light(n), -to_eye, distance, 1.0).rgb;
        color = mix(color, foam, amount);
    }
    return vec4<f32>(color, 1.0);
}

// The screen position where a ray through `p` bent to `bent` meets what is `thickness`
// metres behind, moved from `here` by the difference to the ray `base`'s.
fn st_bent_uv(p: vec3<f32>, base: vec3<f32>, bent: vec3<f32>, here: vec2<f32>, thickness: f32) -> vec2<f32> {
    if (dot(bent, bent) <= 0.0 || dot(base, base) <= 0.0 || thickness <= 0.0) {
        return here;
    }
    let shift = st_uv(p + bent * thickness) - st_uv(p + base * thickness);
    return clamp(here + shift, vec2<f32>(0.0), vec2<f32>(1.0));
}
