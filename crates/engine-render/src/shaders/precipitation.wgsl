// ---- rain and snow (REN-14, decision 0409) ----
// Appended to pbr.wgsl, so it shares `view`, `lights`, the main light and `finish` (fog, tone
// mapping, the bloom target). Drawn as instanced quads with no vertex buffer: drop `i` starts
// at a hashed place in a box that follows the eye and wraps round it, falls with the offset of
// its speed class (worked out on the CPU in double precision and kept inside the box), and is
// drawn as a streak along its path (rain) or a soft round flake (snow), at least
// `extra.z` pixels wide and fainter when the drop is smaller than that. A drop under what the
// roof map (depth seen from straight above) holds is not drawn.

struct PrecipU {
    size: vec4<f32>,           // xyz = box (m), w = drops
    misc: vec4<f32>,           // x = box bottom below the eye (m), y = 1 for snow, z = streak time (s), w = wander time (s)
    velocity: vec4<f32>,       // xyz = fall velocity at speed factor 1 (m/s), w = drop width (m)
    offsets: array<vec4<f32>, 4>, // per speed class: xyz = offset inside the box, w = speed factor
    roof: mat4x4<f32>,         // world to the roof map's clip space
    extra: vec4<f32>,          // x = slack under a roof (depth; 0: no roof map), y = its size (texels), z = least width (px), w = opacity
};
@group(2) @binding(0) var<uniform> precip: PrecipU;
@group(2) @binding(1) var roof_map: texture_depth_2d;

struct PrecipOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) world: vec3<f32>,
    @location(1) uv: vec2<f32>, // x across (-1 to 1), y along (-1 tail to 1 head)
    @location(2) @interpolate(flat) alpha: f32,
};

fn precip_hash(i: u32, salt: u32) -> f32 {
    var h = i * 747796405u + salt * 2891336453u;
    h = ((h >> ((h >> 28u) + 4u)) ^ h) * 277803737u;
    h = (h >> 22u) ^ h;
    return f32(h & 0xffffffu) / 16777216.0;
}

@vertex
fn vs_precip(@builtin(vertex_index) v: u32, @builtin(instance_index) i: u32) -> PrecipOut {
    var out: PrecipOut;
    // Outside the clip volume: a drop that is not drawn costs its six vertices only.
    out.clip = vec4<f32>(0.0, 0.0, -1.0, 1.0);
    out.world = vec3<f32>(0.0);
    out.uv = vec2<f32>(0.0);
    out.alpha = 0.0;
    let size = precip.size.xyz;
    let speed_class = precip.offsets[i & 3u];
    let snow = precip.misc.y > 0.5;
    let eye = view.eye.xyz;
    let centre = eye + vec3<f32>(0.0, 0.5 * size.y - precip.misc.x, 0.0);
    let start = vec3<f32>(precip_hash(i, 1u), precip_hash(i, 2u), precip_hash(i, 3u)) * size + speed_class.xyz;
    var p = start - centre;
    p = p - size * floor(p / size + 0.5);
    if (snow) {
        // Flakes wander; both periods divide the wander time's 600 s wrap.
        let ph = precip_hash(i, 4u) * 6.2831853;
        let t = precip.misc.w;
        p.x = p.x + 0.3 * sin(1.5707963 * t + ph);
        p.z = p.z + 0.3 * sin(2.4085544 * t + 1.7 * ph);
    }
    let head = centre + p;
    let edge = abs(p) / (0.5 * size);
    var alpha = (1.0 - smoothstep(0.7, 1.0, max(edge.x, max(edge.y, edge.z))))
        * smoothstep(0.25, 1.0, length(head - eye));
    if (alpha <= 0.0) {
        return out;
    }
    if (precip.extra.x > 0.0) {
        let rc = precip.roof * vec4<f32>(head, 1.0);
        let uv = vec2<f32>(rc.x * 0.5 + 0.5, 0.5 - rc.y * 0.5);
        if (all(uv >= vec2<f32>(0.0)) && all(uv < vec2<f32>(1.0))) {
            let roof = textureLoad(roof_map, vec2<i32>(uv * precip.extra.y), 0);
            // Orthographic from above: farther than the roof's depth is under it (5 cm of slack).
            if (rc.z > roof + precip.extra.x) {
                return out;
            }
        }
    }
    let tail = head - precip.velocity.xyz * speed_class.w * precip.misc.z;
    let ca = view.view_proj * vec4<f32>(head, 1.0);
    let cb = view.view_proj * vec4<f32>(tail, 1.0);
    if (ca.w < 0.05 || cb.w < 0.05) {
        return out;
    }
    let half_vp = view.viewport.xy * 0.5;
    let sa = ca.xy / ca.w * half_vp;
    let sb = cb.xy / cb.w * half_vp;
    let run = sa - sb;
    let len = length(run);
    let dir = select(vec2<f32>(0.0, 1.0), run / len, len > 1e-3);
    let perp = vec2<f32>(-dir.y, dir.x);
    // The drop's width in pixels at its distance (the projection's y scale is the length of
    // the view-projection's second row).
    let p11 = length(vec3<f32>(view.view_proj[0].y, view.view_proj[1].y, view.view_proj[2].y));
    let world_px = precip.velocity.w * p11 * half_vp.y / ca.w;
    let width = max(world_px, precip.extra.z);
    alpha = alpha * precip.extra.w * max(world_px / width, select(0.4, 0.35, snow));
    let along = select(0.0, 1.0, v == 1u || v == 2u || v == 4u);
    let side = select(-1.0, 1.0, v == 2u || v == 4u || v == 5u);
    var c = mix(cb, ca, along);
    let px = perp * side * (0.5 * width) + dir * (along * 2.0 - 1.0) * (0.5 * width);
    c = vec4<f32>(c.xy + px / half_vp * c.w, c.zw);
    out.clip = c;
    out.world = mix(tail, head, along);
    out.uv = vec2<f32>(side, along * 2.0 - 1.0);
    out.alpha = alpha;
    return out;
}

@fragment
fn fs_precip(in: PrecipOut) -> @location(0) vec4<f32> {
    let up = vec3<f32>(0.0, 1.0, 0.0);
    let l = main_light_direction();
    var a = in.alpha;
    // Read once for both kinds: an inlining compiler (FXC) would copy the layer's density into
    // each branch.
    let shade = cloud_shade(in.world, l);
    var color: vec3<f32>;
    if (precip.misc.y > 0.5) {
        a = a * clamp(1.0 - dot(in.uv, in.uv), 0.0, 1.0);
        color = 0.9 * (sky_light(up) + main_light_color() * max(l.y, 0.0) * shade);
    } else {
        // Water lets light through: a streak shows the sky and a little of the sun.
        a = a * (1.0 - abs(in.uv.x)) * (0.35 + 0.65 * (in.uv.y * 0.5 + 0.5));
        color = 0.7 * sky_light(up) + 0.2 * main_light_color() * shade;
    }
    let ray = in.world - view.eye.xyz;
    let dist = max(length(ray), 1e-4);
    return finish(color, ray / dist, dist, a);
}
