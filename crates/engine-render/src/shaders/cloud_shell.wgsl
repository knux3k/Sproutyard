// ---- the cloud layer seen from inside and above (REN-16, decision 0598) ----
// Appended to pbr.wgsl and sky.wgsl (it shares `view`, `lights`, `sky_u`, the density of
// pbr.wgsl and `finish`). A full-screen triangle drawn after the sky: per pixel the part of
// the eye's ray inside the layer and the column under it down to the ground, one density
// read where the ray enters each (two more for the light on the layer's top), so the cost
// follows the pixels covered and never the world. Each pixel writes the depth where its
// cloud stands, so the depth test hides it behind nearer ground.
//
// What draws where, on flat ground: the sky pass keeps the layer above an eye under its top
// (as REN-14 drew it), this pass the layer below an eye inside or above it, and rain shafts
// under cloud wherever the far grid has rain. On a round world this pass draws all of it.

const SHELL_RAIN: f32 = 0.00012; // light lost per metre of shaft at 1 mm/h (times rate^0.6)
const SHELL_SNOW: f32 = 3.0;     // snow hides more than the same water as rain
const SHELL_SHAFT_STEPS: i32 = 8; // samples along a ray's stretch under the layer
const SHELL_NEAR: f32 = 1500.0;  // shafts start this far from the eye (nearer: REN-14's drops)
const SHELL_FAR: f32 = 1e30;

struct ShellOut {
    @location(0) color: vec4<f32>,
    @builtin(frag_depth) depth: f32,
};

struct HalfOut {
    @location(0) color: vec4<f32>,
    @location(1) depth: vec4<f32>,
};

// The ray's way in and out of a sphere of radius `r` round the planet's centre (`q` is the eye
// from the centre): (near, far), or (SHELL_FAR, -SHELL_FAR) when it misses.
fn shell_sphere(q: vec3<f32>, d: vec3<f32>, r: f32) -> vec2<f32> {
    let b = dot(q, d);
    let c = (length(q) - r) * (length(q) + r);
    let disc = b * b - c;
    if (disc < 0.0) {
        return vec2<f32>(SHELL_FAR, -SHELL_FAR);
    }
    let s = sqrt(disc);
    return vec2<f32>(-b - s, -b + s);
}

// Height of a place above the ground (y = 0, or the round world's sphere) and the way up there.
// Round a world, the one `cloud_sel` names (REN-20).
fn shell_height(p: vec3<f32>) -> f32 {
    if (cloud_round()) {
        let pl = cloud_world_at(cloud_world_index(p));
        return length(p - pl.xyz) - pl.w;
    }
    return p.y;
}

fn shell_up(p: vec3<f32>) -> vec3<f32> {
    if (cloud_round()) {
        return normalize(p - cloud_world_at(cloud_world_index(p)).xyz);
    }
    return vec3<f32>(0.0, 1.0, 0.0);
}

// The pieces of the ray from the eye `e` along `d` that this pass draws: x..y in the layer,
// z..w in the column under it down to the ground. An empty piece has its end before its start.
fn shell_pieces(e: vec3<f32>, d: vec3<f32>) -> array<vec2<f32>, 2> {
    let base = lights.cloud.x;
    let top = base + lights.cloud.y;
    var cloud = vec2<f32>(0.0, -1.0);
    var shaft = vec2<f32>(0.0, -1.0);
    if (cloud_round()) {
        let pl = cloud_world_at(max(cloud_sel, 0));
        let q = e - pl.xyz;
        let r = pl.w;
        let ground = shell_sphere(q, d, r);
        let inner = shell_sphere(q, d, r + base);
        let outer = shell_sphere(q, d, r + top);
        // Nothing past the ground.
        let stop = select(SHELL_FAR, ground.x, ground.x > 0.0);
        let a0 = max(outer.x, 0.0);
        let a1 = min(outer.y, stop);
        if (inner.y > a0 && inner.x < inner.y) {
            if (inner.x > a0) {
                cloud = vec2<f32>(a0, min(inner.x, a1));
            } else if (stop > inner.y) {
                // From under the layer: the cloud after leaving the inner sphere.
                cloud = vec2<f32>(inner.y, a1);
            }
            shaft = vec2<f32>(max(inner.x, 0.0), min(inner.y, stop));
        } else {
            cloud = vec2<f32>(a0, a1);
        }
        return array<vec2<f32>, 2>(cloud, shaft);
    }
    // Flat ground: planes at the base and top, and the ground at y = 0.
    let dy = select(min(d.y, -1e-6), max(d.y, 1e-6), d.y >= 0.0);
    let tb = (base - e.y) / dy;
    let tt = (top - e.y) / dy;
    let tg = (0.0 - e.y) / dy;
    // The sky pass keeps the layer seen from under its base and above an eye inside it.
    if (e.y >= base && d.y <= 0.0) {
        cloud = vec2<f32>(max(min(tb, tt), 0.0), max(tb, tt));
    }
    if (e.y > 0.0) {
        shaft = vec2<f32>(max(min(tb, tg), 0.0), max(tb, tg));
    }
    return array<vec2<f32>, 2>(cloud, shaft);
}

// Two tangent directions at a place (east and north on flat ground).
fn shell_tangents(up: vec3<f32>) -> array<vec3<f32>, 2> {
    var x = cross(up, vec3<f32>(0.0, 0.0, 1.0));
    if (dot(x, x) < 1e-6) {
        x = vec3<f32>(1.0, 0.0, 0.0);
    }
    x = normalize(x);
    return array<vec3<f32>, 2>(x, cross(x, up));
}

struct ShellLook {
    color: vec3<f32>,
    alpha: f32,
    // Distance at which the look stands: the depth it writes.
    at: f32,
};

// The layer and the shafts under it along the eye's ray `d`, `pix` radians per pixel.
fn shell_look(e: vec3<f32>, d: vec3<f32>, pix: f32) -> ShellLook {
    var out = ShellLook(vec3<f32>(0.0), 0.0, SHELL_FAR);
    let pieces = shell_pieces(e, d);
    let depth = lights.cloud.y;
    let base = lights.cloud.x;
    let l = main_light_direction();
    let ambient = 0.7 * sky_light(vec3<f32>(0.0, 1.0, 0.0)) + 0.3 * sky_light(vec3<f32>(0.0, -1.0, 0.0));
    // Far cloud melts into what is behind it; from high up the layer is seen farther.
    let over = max(shell_height(e) - base - depth, 0.0);
    let fade_m = CLOUD_FADE + 4.0 * over;

    var cloud_c = vec3<f32>(0.0);
    var cloud_a = 0.0;
    var cloud_ext = 0.0;
    let c = pieces[0];
    if (c.y > c.x) {
        let p = e + d * c.x;
        let up = shell_up(p);
        // Detail by distance: octaves whose features span more than two pixels.
        let foot = max(c.x * pix, 1.0);
        let k = clamp(log2(1500.0 / foot), 0.0, 4.0);
        // One read of the field's cover serves every sample of this piece.
        let cover = cloud_cover_any(p, true).x;
        let density = cloud_density_cover(p, k, cover);
        let fade = exp(-max(c.x - over, 0.0) / fade_m);
        if (density > 0.0 && fade > 0.01) {
            let remain = clamp(base + depth - shell_height(p), 0.0, depth);
            let path = min(c.y - c.x, 8.0 * depth);
            cloud_ext = density * CLOUD_SIGMA;
            // Without detail a cell is part cloud and part clear sky, not thin cloud all over:
            // its share of the layer covers, and that share is as opaque as cloud.
            let solid = 1.0 - exp(-cloud_ext * path);
            let spread = cloud_share(cover) * (1.0 - exp(-CLOUD_SIGMA * path));
            cloud_a = mix(spread, solid, clamp(k, 0.0, 1.0)) * fade;
            var sun = vec3<f32>(0.0);
            let cos_l = dot(l, up);
            if (cos_l > 0.0) {
                let t = shell_tangents(up);
                let flat_l = l - up * cos_l;
                let toward = cloud_density_cover(p + flat_l * (0.5 * remain / max(cos_l, 0.15)), min(k, 1.0), cover);
                let self_shade = exp(-toward * remain * CLOUD_SIGMA * 0.6);
                let thick = exp(-density * remain * CLOUD_SIGMA * 0.5);
                sun = main_light_color() * (0.2 + 0.8 * self_shade) * mix(0.3, 1.0, thick)
                    * (0.5 + 0.5 * cloud_phase(dot(d, l)));
                // The top in relief: domes as tall as half the layer where it is dense, lit
                // by the sun's angle on them. Only where the ray enters near the top, so a
                // climb through the layer does not jump.
                // Fades in with the second octave, so it never switches on at a distance.
                let top_w = smoothstep(0.85, 1.0, 1.0 - remain / depth) * clamp(k - 1.0, 0.0, 1.0);
                if (top_w > 0.0) {
                    let step = max(foot * 1.5, 150.0);
                    let kx = clamp(k - 1.0, 0.0, 2.0);
                    let gx = (cloud_density_cover(p + t[0] * step, kx, cover) - density) / step;
                    let gz = (cloud_density_cover(p + t[1] * step, kx, cover) - density) / step;
                    let n = normalize(up - (t[0] * gx + t[1] * gz) * (0.5 * depth));
                    let lam = clamp(max(dot(n, l), 0.0) / max(cos_l, 0.1), 0.25, 1.5);
                    sun = sun * mix(1.0, lam, top_w);
                }
            }
            cloud_c = 0.9 * (sun + ambient) * sky_u.ground.w;
        }
    }

    var shaft_c = vec3<f32>(0.0);
    var shaft_a = 0.0;
    var shaft_ext = 0.0;
    var s = vec2<f32>(max(pieces[1].x, SHELL_NEAR), pieces[1].y);
    // Behind cloud that hides all, no shaft is seen.
    let hidden = c.y > c.x && c.x <= s.x && cloud_a > 0.98;
    if (s.y > s.x && !hidden) {
        // Rain falls from cloud: the shaft follows the cloud over it, without detail. A few
        // steps over the stretch the haze leaves visible find the field's showers on it.
        let end = min(s.y, s.x + 3.0 * fade_m);
        let step = (end - s.x) / f32(SHELL_SHAFT_STEPS);
        var depth_sum = 0.0;
        var snow_sum = 0.0;
        var first = -1.0;
        for (var i = 0; i < SHELL_SHAFT_STEPS; i = i + 1) {
            let t = s.x + (f32(i) + 0.5) * step;
            let m = e + d * t;
            let cr = cloud_cover_any(m, false);
            let rate = abs(cr.y);
            if (rate > 0.0) {
                let over_it = clamp(cloud_share(cr.x) * 2.0, 0.0, 1.0);
                let snow = select(1.0, SHELL_SNOW, cr.y < 0.0);
                let ext = SHELL_RAIN * pow(rate, 0.6) * snow * over_it;
                let od = ext * step * exp(-max(t - over, 0.0) / fade_m);
                depth_sum = depth_sum + od;
                snow_sum = snow_sum + od * f32(cr.y < 0.0);
                if (first < 0.0 && od > 0.0) {
                    first = t - 0.5 * step;
                    shaft_ext = ext;
                }
            }
        }
        if (depth_sum > 0.0) {
            shaft_a = 1.0 - exp(-depth_sum);
            let m = e + d * first;
            let up = shell_up(m);
            let lit = ambient + main_light_color() * 0.35 * max(dot(up, l), 0.0);
            shaft_c = 0.9 * lit * mix(0.75, 1.1, snow_sum / depth_sum) * sky_u.ground.w;
            s.x = first;
        }
    }

    // Front to back: whichever piece the ray meets first is in front.
    let cloud_first = c.x <= s.x;
    var front_c = shaft_c;
    var front_a = shaft_a;
    var back_c = cloud_c;
    var back_a = cloud_a;
    var front_at = s.x;
    var front_ext = shaft_ext;
    if (cloud_first) {
        front_c = cloud_c;
        front_a = cloud_a;
        back_c = shaft_c;
        back_a = shaft_a;
        front_at = c.x;
        front_ext = cloud_ext;
    }
    if (front_a <= 0.0) {
        front_at = select(c.x, s.x, cloud_first);
        front_ext = select(cloud_ext, shaft_ext, cloud_first);
    }
    out.alpha = 1.0 - (1.0 - front_a) * (1.0 - back_a);
    if (out.alpha > 0.0) {
        out.color = (front_c * front_a + back_c * back_a * (1.0 - front_a)) / out.alpha;
    }
    // It stands where the first piece starts to hide what is behind (a quarter of the light
    // lost), so ground just ahead of an eye inside cloud stays clear.
    out.at = front_at + min(0.29 / max(front_ext, 1e-9), 8.0 * depth);
    return out;
}

// The layer round every world along the ray, finished (straight alpha) and where it stands:
// on flat ground or round one world one look; round two worlds each is drawn on its own
// (`cloud_sel`) and the nearer laid over the farther, so a moon's cloud passes in front of its
// planet's. A ray that misses a world's outer sphere costs one sphere test there.
struct ShellBoth {
    color: vec4<f32>,
    at: f32,
};

fn shell_both(e: vec3<f32>, d: vec3<f32>, pix: f32) -> ShellBoth {
    cloud_sel = 0;
    let a = shell_look(e, d, pix);
    var out = ShellBoth(vec4<f32>(0.0), a.at);
    if (a.alpha >= 1.0 / 512.0) {
        out.color = finish(a.color, d, a.at, a.alpha);
    }
    if (lights.cloud_planet2.w > 0.0) {
        cloud_sel = 1;
        let b = shell_look(e, d, pix);
        if (b.alpha >= 1.0 / 512.0) {
            let cb = finish(b.color, d, b.at, b.alpha);
            var front = out.color;
            var back = cb;
            if (b.at < a.at || out.color.a <= 0.0) {
                front = cb;
                back = out.color;
                out.at = b.at;
            }
            let alpha = front.a + back.a * (1.0 - front.a);
            let rgb = (front.rgb * front.a + back.rgb * back.a * (1.0 - front.a)) / max(alpha, 1e-6);
            out.color = vec4<f32>(rgb, alpha);
        }
    }
    cloud_sel = -1;
    return out;
}

// The eye's ray through a point of the screen, and the angle one pixel spans there.
fn shell_ray(ndc: vec2<f32>) -> vec4<f32> {
    let near = view.inv_view_proj * vec4<f32>(ndc, 0.0, 1.0);
    let far = view.inv_view_proj * vec4<f32>(ndc, 1.0, 1.0);
    let d = normalize(far.xyz / far.w - near.xyz / near.w);
    let up = ndc + vec2<f32>(0.0, 2.0 * view.viewport.w);
    let near2 = view.inv_view_proj * vec4<f32>(up, 0.0, 1.0);
    let far2 = view.inv_view_proj * vec4<f32>(up, 1.0, 1.0);
    let d2 = normalize(far2.xyz / far2.w - near2.xyz / near2.w);
    return vec4<f32>(d, length(d2 - d));
}

// Depth of the place `t` along the ray, as the depth test reads it.
fn shell_depth(e: vec3<f32>, d: vec3<f32>, t: f32) -> f32 {
    let c = view.view_proj * vec4<f32>(e + d * t, 1.0);
    return clamp(c.z / c.w, 0.0, 1.0);
}

@fragment
fn fs_cloud_shell(in: SkyOut) -> ShellOut {
    let ray = shell_ray(in.ndc);
    let e = view.eye.xyz;
    let look = shell_both(e, ray.xyz, ray.w);
    if (look.color.a < 1.0 / 512.0) {
        discard;
    }
    var out: ShellOut;
    out.color = look.color;
    out.depth = shell_depth(e, ray.xyz, look.at);
    return out;
}

// Half resolution (`CloudQuality`): the look into a half-size image and the depth it stands
// at beside it; `fs_cloud_compose` lays it over the view.
@fragment
fn fs_cloud_half(in: SkyOut) -> HalfOut {
    let ray = shell_ray(in.ndc);
    let e = view.eye.xyz;
    let look = shell_both(e, ray.xyz, ray.w);
    var out: HalfOut;
    out.color = vec4<f32>(0.0);
    out.depth = vec4<f32>(1.0, 0.0, 0.0, 0.0);
    if (look.color.a >= 1.0 / 512.0) {
        // Premultiplied, so the stretched image blends without dark rims.
        let c = look.color;
        out.color = vec4<f32>(c.rgb * c.a, c.a);
        out.depth = vec4<f32>(shell_depth(e, ray.xyz, look.at), 0.0, 0.0, 0.0);
    }
    return out;
}

@group(3) @binding(0) var half_color: texture_2d<f32>;
@group(3) @binding(1) var half_depth: texture_2d<f32>;
@group(3) @binding(2) var half_samp: sampler;

@fragment
fn fs_cloud_compose(in: SkyOut) -> ShellOut {
    let uv = vec2<f32>(in.ndc.x * 0.5 + 0.5, 0.5 - in.ndc.y * 0.5);
    let c = textureSampleLevel(half_color, half_samp, uv, 0.0);
    let size = vec2<i32>(textureDimensions(half_depth));
    let texel = clamp(vec2<i32>(uv * vec2<f32>(size)), vec2<i32>(0), size - 1);
    let z = textureLoad(half_depth, texel, 0).r;
    if (c.a < 1.0 / 512.0) {
        discard;
    }
    var out: ShellOut;
    out.color = c;
    out.depth = z;
    return out;
}
