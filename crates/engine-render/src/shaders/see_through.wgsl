// See-through surfaces that read the scene (REN-9, decisions 0395 and 0396). Appended to
// pbr.wgsl for the pipelines of renderer/see_through.rs only: the standard pipelines never
// see group 3 here, so game shaders keep group 3 for themselves.
//
// - fs_see_through: the lit surface over what is behind it, read from the colour copy at
//   the bent position, blurred and tinted, faded in where it meets geometry.
// - fs_crossing: the order-independent blend (weighted, after McGuire and Bavoil 2013):
//   each surface adds its weighted colour to `accum` and multiplies `reveal` by what it lets
//   through; fs_crossing_composite turns both into one layer over the scene.
// - fs_scene_blit: draws the colour copy back into a single-sampled world target.

struct SeeThroughU {
    bend: vec4<f32>, // refraction index, thickness (m), blur 0..1, fade (m)
    tint: vec4<f32>, // rgb = light passing through, w = 1 for the crossing blend
    // Water (WLD-5, water.wgsl): zero for every other surface.
    water_a: vec4<f32>, // rgb = shallow tint, w = clarity (m)
    water_b: vec4<f32>, // rgb = deep colour, w = foam (m)
    water_c: vec4<f32>, // waves 0..1, wave size (m), wave speed (m/s), 1 for water
};

@group(3) @binding(0) var scene_color: texture_2d<f32>;
@group(3) @binding(1) var scene_depth: texture_depth_2d;
@group(3) @binding(2) var scene_samp: sampler;
@group(3) @binding(3) var<storage, read> see_through: array<SeeThroughU>;
// Group 3 of the composite only (another layout: these are the crossing pass's targets).
@group(3) @binding(4) var oit_accum: texture_2d<f32>;
@group(3) @binding(5) var oit_reveal: texture_2d<f32>;

// The settings of a draw: its slot (1 and up) rides in the instance's emissive w.
fn st_settings(in: VsOut) -> SeeThroughU {
    let last = arrayLength(&see_through) - 1u;
    return see_through[min(u32(max(in.emissive.w - 0.5, 0.0)), last)];
}

fn st_uv(p: vec3<f32>) -> vec2<f32> {
    let h = view.view_proj * vec4<f32>(p, 1.0);
    return vec2<f32>(h.x / h.w * 0.5 + 0.5, 0.5 - h.y / h.w * 0.5);
}

// Distance from the eye to the opaque scene at `uv` (very far where nothing is drawn).
fn st_scene_distance(uv: vec2<f32>) -> f32 {
    let dims = vec2<i32>(textureDimensions(scene_depth));
    let px = clamp(vec2<i32>(uv * vec2<f32>(dims)), vec2<i32>(0), dims - vec2<i32>(1));
    let d = textureLoad(scene_depth, px, 0);
    if (d >= 1.0) {
        return 1e30;
    }
    let w = view.inv_view_proj * vec4<f32>(uv.x * 2.0 - 1.0, 1.0 - uv.y * 2.0, d, 1.0);
    return length(w.xyz / w.w - view.eye.xyz);
}

// 1 where the scene is at least `fade` metres behind the surface, down to 0 where they meet.
fn st_fade(st: SeeThroughU, distance: f32, uv: vec2<f32>) -> f32 {
    if (st.bend.w <= 0.0) {
        return 1.0;
    }
    return clamp((st_scene_distance(uv) - distance) / st.bend.w, 0.0, 1.0);
}

@fragment
fn fs_see_through(in: VsOut, @builtin(front_facing) front: bool) -> @location(0) vec4<f32> {
    let st = st_settings(in);
    // Water lights its surface with moving normals (water.wgsl); lit here, outside any
    // branch, because lighting takes screen-space derivatives.
    var lit_in = in;
    lit_in.normal = water_normal(in, st);
    let surface = lit_pixel(lit_in, front, false, true);
    if (st.water_c.w > 0.5) {
        return water_pixel(lit_in, front, st, surface, in.normal);
    }
    let to_eye = view.eye.xyz - in.world_pos;
    let distance = length(to_eye);
    let dims = vec2<f32>(textureDimensions(scene_color));
    let here = in.clip.xy / dims;
    let fade = st_fade(st, distance, here);
    // Where the ray leaves after `thickness` metres, bent and straight: the difference of
    // their screen positions moves the lookup. Bending shrinks with the fade, so what touches
    // the surface is not pulled from elsewhere.
    var uv = here;
    if (st.bend.x > 1.0 && st.bend.y > 0.0) {
        var n = normalize(in.normal);
        if (!front) {
            n = -n;
        }
        let straight = -to_eye / max(distance, 1e-6);
        let bent = refract(straight, n, 1.0 / st.bend.x);
        if (dot(bent, bent) > 0.0) {
            let shift = st_uv(in.world_pos + bent * st.bend.y) - st_uv(in.world_pos + straight * st.bend.y);
            let moved = clamp(here + shift * fade, vec2<f32>(0.0), vec2<f32>(1.0));
            // What lies in front of the surface is not behind it: keep the straight view.
            if (st_scene_distance(moved) > distance) {
                uv = moved;
            }
        }
    }
    var behind = vec4<f32>(0.0);
    if (st.bend.z > 0.0) {
        // Rough transmission: a disc of taps (Vogel spiral), up to 3% of the image height.
        let radius = st.bend.z * 0.03 * vec2<f32>(dims.y / dims.x, 1.0);
        for (var k = 0; k < 12; k = k + 1) {
            let a = f32(k) * 2.39996;
            let r = sqrt((f32(k) + 0.5) / 12.0);
            let o = vec2<f32>(cos(a), sin(a)) * r * radius;
            behind += textureSampleLevel(scene_color, scene_samp, clamp(uv + o, vec2<f32>(0.0), vec2<f32>(1.0)), 0.0);
        }
        behind = behind / 12.0;
    } else {
        behind = textureSampleLevel(scene_color, scene_samp, uv, 0.0);
    }
    // The copy is already fogged at the distance of what is behind; the surface's own light
    // was fogged at its own distance by `finish`.
    let tint = mix(vec3<f32>(1.0), st.tint.rgb, fade);
    let cover = clamp(surface.a * fade, 0.0, 1.0);
    return vec4<f32>(surface.rgb * cover + behind.rgb * tint * (1.0 - cover), cover + behind.a * (1.0 - cover));
}

struct CrossingOut {
    @location(0) accum: vec4<f32>,
    @location(1) reveal: vec4<f32>,
};

@fragment
fn fs_crossing(in: VsOut, @builtin(front_facing) front: bool) -> CrossingOut {
    let surface = lit_pixel(in, front, false, true);
    let st = st_settings(in);
    let distance = length(view.eye.xyz - in.world_pos);
    let fade = st_fade(st, distance, in.clip.xy / vec2<f32>(textureDimensions(scene_depth)));
    let a = clamp(surface.a * fade, 0.0, 1.0);
    // Nearer surfaces weigh more (the distance weight of McGuire and Bavoil, equation 10),
    // capped so bright floating-point light times the weight stays inside half floats.
    let z = distance;
    let w = a * clamp(10.0 / (1e-5 + pow(z / 5.0, 2.0) + pow(z / 200.0, 6.0)), 1e-2, 300.0);
    var out: CrossingOut;
    out.accum = vec4<f32>(surface.rgb * a, a) * w;
    out.reveal = vec4<f32>(a);
    return out;
}

@vertex
fn vs_st_full(@builtin(vertex_index) i: u32) -> @builtin(position) vec4<f32> {
    let p = vec2<f32>(f32((i << 1u) & 2u), f32(i & 2u)) * 2.0 - 1.0;
    return vec4<f32>(p, 0.0, 1.0);
}

@fragment
fn fs_crossing_composite(@builtin(position) p: vec4<f32>) -> @location(0) vec4<f32> {
    let px = vec2<i32>(p.xy);
    let reveal = textureLoad(oit_reveal, px, 0).r;
    if (reveal >= 0.999) {
        discard;
    }
    let acc = textureLoad(oit_accum, px, 0);
    return vec4<f32>(acc.rgb / max(acc.a, 1e-5), 1.0 - reveal);
}

@fragment
fn fs_scene_blit(@builtin(position) p: vec4<f32>) -> @location(0) vec4<f32> {
    return textureLoad(scene_color, vec2<i32>(p.xy), 0);
}
