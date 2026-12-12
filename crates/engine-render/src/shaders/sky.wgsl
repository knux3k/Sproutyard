// ---- sky (REN-8, decisions 0393 and 0394) ----
// Appended to pbr.wgsl, so it shares `view`, `lights`, `SkyOut`, `vs_sky` and `finish` (fog,
// tone mapping, the bloom target). The source that is appended next defines
// `fn sky_scene(d: vec3<f32>) -> vec3<f32>`: the engine's skies, or a game's `sky` function.
// The atmosphere here and `dome_radiance` in environment.rs are the same function; change
// both together.

struct SkyU {
    zenith: vec4<f32>,    // rgb; w = kind (0 gradient, 1 atmosphere, 2 game shader)
    horizon: vec4<f32>,   // rgb; w = haze
    ground: vec4<f32>,    // rgb; w = intensity
    sun: vec4<f32>,       // xyz = toward the sun; w = cosine of the disc radius (2: no disc)
    sun_color: vec4<f32>, // rgb = first directional light's color times illuminance; w = stars
    stars: vec4<f32>,     // xyz = celestial pole; w = how far the sky has turned (radians)
    clock: vec4<f32>,     // x = hours (-1 without TimeOfDay), y = game time (seconds)
};
@group(2) @binding(0) var<uniform> sky_u: SkyU;

// What a game's `sky` function gets (SHADERS.md, "Game skies").
struct SkyIn {
    dir: vec3<f32>,       // direction looked at (world, normalized)
    sun: vec3<f32>,       // toward the sun (normalized)
    sun_color: vec3<f32>, // first directional light's color times illuminance
    day: f32,             // 1 by day, 0 by night, in between at twilight
    hours: f32,           // TimeOfDay hours, -1 without one
    time: f32,            // game time in seconds
};

const SKY_RAYLEIGH: vec3<f32> = vec3<f32>(0.05, 0.12, 0.30);
const SKY_SUN: f32 = 14.0;
const SKY_NIGHT: vec3<f32> = vec3<f32>(0.0012, 0.0018, 0.0035);
const SKY_DISC: f32 = 40.0;
const SKY_MIE_G: f32 = 0.76;

fn sky_smooth(a: f32, b: f32, x: f32) -> f32 {
    let t = clamp((x - a) / (b - a), 0.0, 1.0);
    return t * t * (3.0 - 2.0 * t);
}

// Air mass along a direction whose sine of elevation is `h` (1 up, about 40 at the horizon).
fn sky_air_mass(h: f32) -> f32 {
    let x = max(h, 0.0);
    return 1.0 / (x + 0.025 * exp(-11.0 * x));
}

// 1 by day, 0 once the sun is about 6 degrees below the horizon.
fn sky_daylight(sun_y: f32) -> f32 {
    return sky_smooth(-0.1, 0.02, sun_y);
}

// Share of the sun's light that crosses the air to the ground, per channel.
fn sky_sun_transmittance(sun_y: f32, haze: f32) -> vec3<f32> {
    let mie = 0.01 + 0.2 * haze;
    return exp(-(SKY_RAYLEIGH + vec3<f32>(mie)) * sky_air_mass(sun_y));
}

// `zenith` overhead, `horizon` level, `ground` below, dimmed while the sun is down.
fn sky_gradient(d: vec3<f32>, sun: vec3<f32>) -> vec3<f32> {
    var c: vec3<f32>;
    if (d.y >= 0.0) {
        c = mix(sky_u.horizon.rgb, sky_u.zenith.rgb, sqrt(d.y));
    } else {
        c = mix(sky_u.horizon.rgb, sky_u.ground.rgb, min(-d.y * 6.0, 1.0));
    }
    return c * mix(0.03, 1.0, sky_smooth(-0.1, 0.05, sun.y));
}

// Single scattering through a plane-parallel air whose density falls exponentially, in
// closed form: in-scatter = m_v (e^(-k m_v) - e^(-k m_s)) / (k (m_s - m_v)) per channel.
fn sky_air(d: vec3<f32>, sun: vec3<f32>, haze: f32) -> vec3<f32> {
    let mie = 0.01 + 0.2 * haze;
    let c = dot(d, sun);
    let phase_r = 3.0 / (16.0 * PI) * (1.0 + c * c);
    let g2 = SKY_MIE_G * SKY_MIE_G;
    let phase_m = (1.0 - g2) / (4.0 * PI * pow(1.0 + g2 - 2.0 * SKY_MIE_G * c, 1.5));
    let mv = sky_air_mass(d.y);
    let ms = sky_air_mass(sun.y);
    let k = SKY_RAYLEIGH + vec3<f32>(mie);
    let x = k * (ms - mv);
    // (1 - e^-x) / x, with its series where x is tiny.
    let f = select(-(exp(-x) - 1.0) / x, 1.0 - x * 0.5 + x * x / 6.0, abs(x) < vec3<f32>(1e-3));
    let scatter = (SKY_RAYLEIGH * phase_r + vec3<f32>(mie * phase_m)) * mv * exp(-k * mv) * f;
    let day = sky_daylight(sun.y);
    return SKY_SUN * scatter * day + SKY_NIGHT * (1.0 - day);
}

// The atmosphere, with lit ground below the horizon.
fn sky_atmosphere(d: vec3<f32>, sun: vec3<f32>) -> vec3<f32> {
    let haze = sky_u.horizon.w;
    if (d.y >= 0.0) {
        return sky_air(d, sun, haze);
    }
    let level = normalize(vec3<f32>(d.x, 0.0, d.z) + vec3<f32>(1e-6, 0.0, 0.0));
    let lit = sky_sun_transmittance(sun.y, haze) * max(sun.y, 0.0) * 0.3
        + vec3<f32>(0.05 * sky_daylight(sun.y) + 0.002);
    return mix(sky_air(level, sun, haze), sky_u.ground.rgb * lit, min(-d.y * 6.0, 1.0));
}

fn sky_hash(p: vec3<i32>) -> u32 {
    var h = (u32(p.x) * 73856093u) ^ (u32(p.y) * 19349663u) ^ (u32(p.z) * 83492791u);
    h = h ^ (h >> 16u);
    h = h * 0x7feb352du;
    h = h ^ (h >> 15u);
    h = h * 0x846ca68bu;
    return h ^ (h >> 16u);
}

// Stars, turned with the hour around the celestial pole, faded in as the sun sets.
fn sky_stars(d: vec3<f32>, sun: vec3<f32>) -> vec3<f32> {
    let amount = sky_u.sun_color.w * (1.0 - sky_smooth(-0.12, -0.02, sun.y)) * sky_smooth(0.0, 0.12, d.y);
    if (amount <= 0.0) {
        return vec3<f32>(0.0);
    }
    let k = sky_u.stars.xyz;
    let a = sky_u.stars.w;
    let r = d * cos(a) + cross(k, d) * sin(a) + k * dot(k, d) * (1.0 - cos(a));
    let p = r * 220.0;
    let cell = vec3<i32>(floor(p));
    let h = sky_hash(cell);
    let pick = f32(h & 0xffffu) / 65535.0;
    if (pick < 0.992) {
        return vec3<f32>(0.0);
    }
    let jitter = vec3<f32>(f32((h >> 16u) & 0xffu), f32((h >> 24u) & 0xffu), f32((h >> 8u) & 0xffu)) / 255.0 * 0.6 + 0.2;
    let dist = length(p - (vec3<f32>(cell) + jitter));
    let b = (pick - 0.992) / 0.008;
    let tint = select(vec3<f32>(0.8, 0.86, 1.0), vec3<f32>(1.0, 0.9, 0.76), (h & 16u) != 0u);
    return tint * amount * (0.03 + 0.6 * b * b * b) * max(0.0, 1.0 - dist * 2.2);
}

// The sun's disc, tinted by the air it crosses, and a pale moon opposite it.
fn sky_discs(d: vec3<f32>, sun: vec3<f32>) -> vec3<f32> {
    let cos_r = sky_u.sun.w;
    if (cos_r > 1.0 || d.y < 0.0) {
        return vec3<f32>(0.0);
    }
    let w = (1.0 - cos_r) * 0.2 + 1e-7;
    let sun_disc = sky_smooth(cos_r - w, cos_r + w, dot(d, sun));
    let moon_disc = sky_smooth(cos_r - w, cos_r + w, dot(d, -sun));
    let day = sky_daylight(sun.y);
    return sky_sun_transmittance(sun.y, sky_u.horizon.w) * SKY_DISC * sun_disc * day
        + vec3<f32>(0.55, 0.57, 0.6) * moon_disc * (1.0 - day);
}

// The engine's skies: gradient or atmosphere, with discs and stars.
fn sky_builtin(d: vec3<f32>) -> vec3<f32> {
    let sun = sky_u.sun.xyz;
    var c: vec3<f32>;
    if (sky_u.zenith.w > 0.5) {
        c = sky_atmosphere(d, sun);
    } else {
        c = sky_gradient(d, sun);
    }
    return c + sky_discs(d, sun) + sky_stars(d, sun);
}

// What a game's `sky` function is called with.
fn sky_input(d: vec3<f32>) -> SkyIn {
    let sun = sky_u.sun.xyz;
    return SkyIn(d, sun, sky_u.sun_color.rgb, sky_daylight(sun.y), sky_u.clock.x, sky_u.clock.y);
}

@fragment
fn fs_sky_dome(in: SkyOut) -> @location(0) vec4<f32> {
    let near = view.inv_view_proj * vec4<f32>(in.ndc, 0.0, 1.0);
    let far = view.inv_view_proj * vec4<f32>(in.ndc, 1.0, 1.0);
    let d = normalize(far.xyz / far.w - near.xyz / near.w);
    let color = sky_scene(d) * sky_u.ground.w;
    // Fogged like the environment background (decision 0397).
    let up = max(d.y, 0.0);
    return finish(color, d, 3.0 / max(lights.fog.w, 1e-4) / (1.0 + 8.0 * up), 1.0);
}

// ---- cloud layer (REN-14, decision 0408) ----
// The sky's entry point while the scene has `Clouds`: the layer of `cloud_density` (pbr.wgsl)
// over the sky behind it, seen from below, or from inside it looking up. Looking down from
// inside or above, the layer is drawn by the cloud shell (cloud_shell.wgsl, REN-16). One density read where the eye's ray meets the layer's base, a
// coarser one toward the sun for the light that crosses it; no marching, so the cost per pixel
// is fixed.
const CLOUD_FADE: f32 = 20000.0; // metres over which far cloud melts into the sky behind it

// Henyey-Greenstein phase with g = 0.6, divided by its value for light that scatters evenly:
// thin cloud glows round the sun.
fn cloud_phase(cos_t: f32) -> f32 {
    let g = 0.6;
    return (1.0 - g * g) / pow(1.0 + g * g - 2.0 * g * cos_t, 1.5);
}

fn sky_clouds(d: vec3<f32>, behind: vec3<f32>) -> vec3<f32> {
    let base = lights.cloud.x;
    let depth = lights.cloud.y;
    let eye = view.eye.xyz;
    if (eye.y >= base + depth || d.y <= 0.0) {
        return behind;
    }
    let t = max(base - eye.y, 0.0) / max(d.y, 1e-4);
    let fade = exp(-t / CLOUD_FADE);
    if (fade < 0.01) {
        return behind;
    }
    let hit = eye.xz + d.xz * t;
    let density = cloud_density(hit, 4);
    if (density <= 0.0) {
        return behind;
    }
    // From inside (REN-16) only the cloud above the eye: `remain` metres of it.
    let remain = select(depth, base + depth - eye.y, eye.y > base);
    let path = min(remain / max(d.y, 0.05), 8.0 * depth);
    let alpha = (1.0 - exp(-density * path * CLOUD_SIGMA)) * fade;
    // Light of the main light (the sun, or TimeOfDay's moon at night) after crossing the
    // layer toward it: thin edges are bright, the base of thick cloud is grey.
    let l = main_light_direction();
    var sun = vec3<f32>(0.0);
    if (l.y > 0.0) {
        let toward = cloud_density(hit + l.xz * (0.5 * remain / max(l.y, 0.15)), 2);
        let self_shade = exp(-toward * remain * CLOUD_SIGMA * 0.6);
        let thick = exp(-density * remain * CLOUD_SIGMA * 0.5);
        sun = main_light_color() * (0.2 + 0.8 * self_shade) * mix(0.3, 1.0, thick)
            * (0.5 + 0.5 * cloud_phase(dot(d, l)));
    }
    let ambient = 0.7 * sky_light(vec3<f32>(0.0, 1.0, 0.0)) + 0.3 * sky_light(vec3<f32>(0.0, -1.0, 0.0));
    let cloud = 0.9 * (sun + ambient) * sky_u.ground.w;
    return mix(behind, cloud, alpha);
}

@fragment
fn fs_sky_clouds(in: SkyOut) -> @location(0) vec4<f32> {
    let near = view.inv_view_proj * vec4<f32>(in.ndc, 0.0, 1.0);
    let far = view.inv_view_proj * vec4<f32>(in.ndc, 1.0, 1.0);
    let d = normalize(far.xyz / far.w - near.xyz / near.w);
    let color = sky_clouds(d, sky_scene(d) * sky_u.ground.w);
    let up = max(d.y, 0.0);
    return finish(color, d, 3.0 / max(lights.fog.w, 1e-4) / (1.0 + 8.0 * up), 1.0);
}
