// Forward PBR: metallic-roughness (glTF), GGX specular, Lambert diffuse, directional
// lights plus an ambient term. Output is linear; the sRGB target encodes it.
// Opt-in looks (decision 0063), each off unless its flag is set: shadows from the first
// directional light, point and spot lights, sky (hemisphere) ambient, emissive, filmic tone
// mapping and fog. Later looks (decisions 0064 to 0067): output to a floating-point target
// for bloom, shadows from point and spot lights, environment lighting and reflections, a sky
// background, and glTF emissive. With every flag off the result is the plain look, bit for bit.

struct ViewU {
    view_proj: mat4x4<f32>,
    eye: vec4<f32>, // xyz = camera position, w = game time in seconds (game shaders)
    inv_view_proj: mat4x4<f32>,
    // This view's light grid (decision 0380): first cell, slice scale, slice bias, slices
    // (0: no grid).
    cluster: vec4<f32>,
    // Target size in pixels: width, height, 1 / width, 1 / height (decision 0711).
    viewport: vec4<f32>,
};

const FLAG_SHADOWS: u32 = 1u;
const FLAG_TONEMAP: u32 = 2u;
const FLAG_FOG: u32 = 4u;
const FLAG_SKY: u32 = 8u;
// Write unclamped linear light for the bloom pass; tone mapping happens there.
const FLAG_HDR: u32 = 16u;
const FLAG_ENV: u32 = 32u;
// Ray-traced shadows and reflections (decision 0093); only the ray tracing variant of this
// shader (raytrace.wgsl in place of the stubs below) ever sees them set.
const FLAG_RT_SHADOWS: u32 = 64u;
const FLAG_RT_REFLECT: u32 = 128u;
const FLAG_PROBES: u32 = 256u; // reflection probes (decision 0092)
const MAX_LOCAL: u32 = 16u;
// Point and spot lights come from the clustered lists below (decision 0380).
const FLAG_CLUSTERS: u32 = 512u;
// Fog thins with height and warms toward the sun (decision 0397); only with FLAG_FOG.
const FLAG_FOG_HEIGHT: u32 = 1024u;
// Roughness raised where the normal changes within a pixel (REN-2, decision 0384);
// strength in `env.z`.
const FLAG_SPECULAR_AA: u32 = 2048u;
// Ambient occlusion on screen (REN-4, decision 0386): `ao_screen` holds this view's.
const FLAG_AO: u32 = 4096u;
// Decals (REN-7, decision 0391): walk the cell's decal list before lighting.
const FLAG_DECALS: u32 = 8192u;
// A cloud layer (REN-14, decision 0408): it shades the main light, and the sky draws it.
const FLAG_CLOUDS: u32 = 16384u;
// A baked light probe grid (REN-11, decision 0398): `grid_light` stands in for ambient light.
const FLAG_LIGHT_GRID: u32 = 32768u;
// Light grid per view: tiles across, tiles down (slices are in `ViewU::cluster`).
const TILES_X: u32 = 16u;
const TILES_Y: u32 = 9u;

struct LightsU {
    direction: array<vec4<f32>, 4>, // xyz = direction the light travels
    radiance: array<vec4<f32>, 4>,  // rgb = color * illuminance
    ambient: vec4<f32>,             // rgb (sky color with FLAG_SKY)
    count: vec4<u32>,               // directional lights, local lights, flags, sun cascades
    ground: vec4<f32>,              // rgb = ground ambient (FLAG_SKY)
    fog: vec4<f32>,                 // rgb = color, w = density
    post: vec4<f32>,                // exposure, shadow texel size, softness (texels), normal offset
    shadow_view_proj: mat4x4<f32>,
    local_pos: array<vec4<f32>, 16>, // xyz = position, w = range
    local_rad: array<vec4<f32>, 16>, // rgb = color * intensity, w = cos outer (< -1: point)
    local_dir: array<vec4<f32>, 16>, // xyz = direction, w = cos inner
    // x = first shadow layer (< 0: no shadow), y = normal offset per meter of distance,
    // z = shadow texel size (uv), w = softness (texels)
    local_shadow: array<vec4<f32>, 16>,
    shadow_mats: array<mat4x4<f32>, 24>, // view-projection per shadow layer
    env: vec4<f32>,                      // intensity, last mip level, specular AA variance
    sh: array<vec4<f32>, 9>,             // environment irradiance / PI (SH9, rgb)
    cascade_mats: array<mat4x4<f32>, 3>, // sun shadow cascades 1 to 3 (decision 0090)
    cascade_offsets: vec4<f32>,          // normal offset (m) per cascade
    rt: vec4<f32>,                       // reflection roughness limit, tan(sun disc radius)
    probe_pos: array<vec4<f32>, 16>,     // probe center, w = 1 when captured
    probe_ext: array<vec4<f32>, 16>,     // probe box half size
    local_fade: array<vec4<f32>, 4>,     // shadow strength of the 16 lights (decision 0381)
    clusters: vec4<u32>,                 // lights in `cluster_lights`
    fog_height: vec4<f32>,               // base height (m), falloff per meter (FLAG_FOG_HEIGHT)
    fog_sun: vec4<f32>,                  // rgb = fog color toward the sun (FLAG_FOG_HEIGHT)
    cloud: vec4<f32>,                    // base height, thickness (m), noise offset x, z (FLAG_CLOUDS)
    cloud_grid: vec4<f32>,               // cover square corner x, z, cell side (m), cells per side
    cloud_cover: array<vec4<f32>, 64>,   // cover 0 to 1 per cell, four per vector, rows along +x
    weather: vec4<f32>,                  // x = how wet surfaces look, 0 to 1 (REN-14)
    cloud_far: vec4<f32>,                // far grid corner x, z, cell side (m), columns (0: none)
    cloud_planet: vec4<f32>,             // round world centre xyz, radius (0: flat ground)
    cloud_planet2: vec4<f32>,            // a second round world (REN-20), radius 0: none
    cloud_far_size: vec4<f32>,           // x = far grid rows, y = octaves of the far noise (4), z = a second world's rows
    grid_min: vec4<f32>,                 // light probe grid: lowest probe, w = spacing (REN-11)
    grid_size: vec4<f32>,                // probes along x, y, z (FLAG_LIGHT_GRID)
};

// One point or spot light, from the uniform arrays or the clustered list.
struct LocalLight {
    pos_range: vec4<f32>,     // xyz = position, w = range
    rad_cos_outer: vec4<f32>, // rgb = color * intensity, w = cos outer (< -1: point)
    dir_cos_inner: vec4<f32>, // xyz = direction, w = cos inner
    shadow: vec4<f32>,        // as `local_shadow`
    extra: vec4<f32>,         // x = shadow strength (1 = full)
};

struct MaterialU {
    emissive: vec4<f32>, // rgb = glTF emissive factor times strength, w = alpha cutoff (0: none)
    uv: vec4<f32>,       // xy = tiling, zw = offset of texture coordinates (decision 0401)
    // x = metres per repeat in world tiling (0: mesh coordinates), y = SURFACE_* bits,
    // z = 1 - occlusion strength, w = rotation of texture coordinates (radians, decision 0385)
    surface: vec4<f32>,
};

// `MaterialU.surface.y` bits (decision 0401). Both off: texture coordinates are the mesh's.
const SURFACE_UV: u32 = 1u;        // texture coordinates through `uv` and `surface.x`
const SURFACE_OCCLUSION: u32 = 2u; // `occlusion_tex` darkens ambient light
const SURFACE_UNLIT: u32 = 4u;     // no lighting: base color plus emissive (decision 0385)


@group(0) @binding(0) var<uniform> view: ViewU;
@group(1) @binding(0) var<uniform> lights: LightsU;
@group(1) @binding(1) var shadow_map: texture_depth_2d_array;
@group(1) @binding(2) var shadow_samp: sampler_comparison;
@group(1) @binding(3) var local_shadow_map: texture_depth_2d_array;
@group(1) @binding(4) var env_tex: texture_2d<f32>;
@group(1) @binding(5) var env_samp: sampler;
@group(1) @binding(10) var probe_tex: texture_2d_array<f32>;
// Clustered light lists (decision 0380): the frame's lights in priority order, then one
// word per grid cell (first index << 8 | count) followed by the index lists.
@group(1) @binding(11) var<storage, read> cluster_lights: array<LocalLight>;
@group(1) @binding(12) var<storage, read> cluster_words: array<u32>;
// Ambient occlusion on screen (REN-4): light left and depth key per texel, at half size.
@group(1) @binding(13) var ao_screen: texture_2d<f32>;

// One decal (REN-7, decision 0391): a box projected along its -y axis.
struct Decal {
    inv: array<vec4<f32>, 3>, // rows of the world-to-box matrix (inside: every |coord| <= 0.5)
    axis_x: vec4<f32>,        // xyz = box x axis (image right), w = opacity
    axis_y: vec4<f32>,        // xyz = box y axis (against the projection), w = roughness (< 0: keep)
    layers: vec4<f32>,        // x = colour layer, y = normal layer (< 0: none)
};
// The frame's decals, oldest first, and per grid cell (the light grid's cells) a word
// (first index << 8 | count) followed by index lists, newest first.
@group(1) @binding(14) var<storage, read> decals: array<Decal>;
@group(1) @binding(15) var<storage, read> decal_words: array<u32>;
@group(1) @binding(16) var decal_images: texture_2d_array<f32>;
@group(1) @binding(17) var decal_samp: sampler;
// Far cloud cells (REN-16, decision 0598): cover in the low 16 bits, rain or snow in the high
// 16, four cells to a vector. A storage buffer, not part of `LightsU`: 9 KB more in that
// uniform made every shader declaring it slower to build on DX12.
@group(1) @binding(18) var<storage, read> cloud_far_cells: array<vec4<u32>>;
// Baked light probe grid (REN-11, decision 0398): x holds three blocks of probes (red, green,
// blue), each texel a colour's [a, bx, by, bz]; `grid_light` reads it.
@group(1) @binding(19) var light_grid: texture_3d<f32>;
@group(2) @binding(0) var<uniform> material: MaterialU;
@group(2) @binding(1) var base_tex: texture_2d<f32>;
@group(2) @binding(2) var mr_tex: texture_2d<f32>;
@group(2) @binding(3) var normal_tex: texture_2d<f32>;
@group(2) @binding(4) var samp: sampler;
@group(2) @binding(5) var emissive_tex: texture_2d<f32>;
@group(2) @binding(6) var occlusion_tex: texture_2d<f32>;

struct VsIn {
    @location(0) position: vec3<f32>,
    @location(1) normal: vec3<f32>,
    @location(2) uv: vec2<f32>,
    @location(13) color: vec4<f32>, // vertex color (white when the mesh has none)
};

// Per-instance data: one entry per drawn copy of a mesh part (GPU instancing).
struct InstIn {
    @location(3) model0: vec4<f32>,
    @location(4) model1: vec4<f32>,
    @location(5) model2: vec4<f32>,
    @location(6) model3: vec4<f32>,
    @location(7) base_color: vec4<f32>,
    // metallic, roughness, normal_scale, bits (1 = normal map, 2 = vertex colors)
    @location(8) params: vec4<f32>,
    @location(12) emissive: vec4<f32>, // rgb = light given off
};

struct VsOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) world_pos: vec3<f32>,
    @location(1) normal: vec3<f32>,
    @location(2) uv: vec2<f32>,
    @location(3) @interpolate(flat) base_color: vec4<f32>,
    @location(4) @interpolate(flat) params: vec4<f32>,
    @location(5) @interpolate(flat) emissive: vec4<f32>,
    @location(6) color: vec4<f32>,
    // A game-shaded bulk copy's own value (decision 0402); zero everywhere else.
    @location(7) @interpolate(flat) value: vec4<f32>,
};

const PARAM_NORMAL_MAP: u32 = 1u;
const PARAM_VERTEX_COLORS: u32 = 2u;
// `InstIn.emissive` holds the copy's value for its game shader, not light (decision 0402).
const PARAM_COPY_VALUE: u32 = 4u;
// No decal lands on this copy (`RefuseDecals`, decision 0392). 8 to 32: debug LOD level.
const PARAM_NO_DECALS: u32 = 64u;

@vertex
fn vs_main(in: VsIn, inst: InstIn) -> VsOut {
    var out: VsOut;
    let model = mat4x4<f32>(inst.model0, inst.model1, inst.model2, inst.model3);
    // Normal matrix as the cofactor matrix of the model's 3x3 part: the inverse-transpose
    // times the determinant. The fragment shader normalizes, so the scale factor cancels;
    // sign(det) keeps normals pointing out on mirrored instances. No CPU inverse needed.
    let c0 = inst.model0.xyz;
    let c1 = inst.model1.xyz;
    let c2 = inst.model2.xyz;
    let k0 = cross(c1, c2);
    let flip = select(1.0, -1.0, dot(c0, k0) < 0.0);
    let cof = mat3x3<f32>(k0, cross(c2, c0), cross(c0, c1)) * flip;
    let world = model * vec4<f32>(in.position, 1.0);
    out.clip = view.view_proj * world;
    out.world_pos = world.xyz;
    out.normal = cof * in.normal;
    out.uv = in.uv;
    out.base_color = inst.base_color;
    out.params = inst.params;
    out.emissive = inst.emissive;
    out.color = in.color;
    return out;
}

// Depth-only pass from the shadow-casting light: group 0 holds the light's view-projection.
@vertex
fn vs_shadow(in: VsIn, inst: InstIn) -> @builtin(position) vec4<f32> {
    let model = mat4x4<f32>(inst.model0, inst.model1, inst.model2, inst.model3);
    return view.view_proj * model * vec4<f32>(in.position, 1.0);
}

// Shadows of cut-out materials (decision 0280): texels under the cutoff cast nothing.
struct MaskedShadowOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) uv: vec2<f32>,
    @location(1) @interpolate(flat) alpha: f32,
};

@vertex
fn vs_shadow_masked(in: VsIn, inst: InstIn) -> MaskedShadowOut {
    let model = mat4x4<f32>(inst.model0, inst.model1, inst.model2, inst.model3);
    var out: MaskedShadowOut;
    out.clip = view.view_proj * model * vec4<f32>(in.position, 1.0);
    out.uv = in.uv;
    out.alpha = inst.base_color.a;
    return out;
}

@fragment
fn fs_shadow_masked(in: MaskedShadowOut) {
    var uv = in.uv;
    if ((u32(material.surface.y + 0.5) & SURFACE_UV) != 0u && material.surface.x <= 0.0) {
        uv = transform_uv(uv);
    }
    if (in.alpha * textureSample(base_tex, samp, uv).a < material.emissive.w) {
        discard;
    }
}

// Game shaders (decision 0181). A game shader may move vertices in world space; these entry
// points are used only by pipelines built for game shaders, so the plain path above stays
// exactly as it was.
struct Vertex {
    position: vec3<f32>, // world space
    normal: vec3<f32>,   // world space, not normalized
    uv: vec2<f32>,
    color: vec4<f32>,
    // Instance color, metallic/roughness/normal scale/bits, as in `InstIn`.
    base_color: vec4<f32>,
    params: vec4<f32>,
    time: f32, // seconds of game time
    value: vec4<f32>, // the bulk copy's `BulkDraw::values` entry; zero for other draws
};

// Light given off and per-copy value of an instance (decision 0402).
fn inst_emissive(inst: InstIn) -> vec4<f32> {
    let copy = (u32(inst.params.w + 0.5) & PARAM_COPY_VALUE) != 0u;
    return select(inst.emissive, vec4<f32>(0.0), copy);
}

fn inst_value(inst: InstIn) -> vec4<f32> {
    let copy = (u32(inst.params.w + 0.5) & PARAM_COPY_VALUE) != 0u;
    return select(vec4<f32>(0.0), inst.emissive, copy);
}

fn hooked_vertex(in: VsIn, inst: InstIn) -> Vertex {
    let model = mat4x4<f32>(inst.model0, inst.model1, inst.model2, inst.model3);
    let c0 = inst.model0.xyz;
    let c1 = inst.model1.xyz;
    let c2 = inst.model2.xyz;
    let k0 = cross(c1, c2);
    let flip = select(1.0, -1.0, dot(c0, k0) < 0.0);
    let cof = mat3x3<f32>(k0, cross(c2, c0), cross(c0, c1)) * flip;
    var v = Vertex((model * vec4<f32>(in.position, 1.0)).xyz, cof * in.normal, in.uv, in.color,
        inst.base_color, inst.params, view.eye.w, inst_value(inst));
    vertex_hook(&v);
    return v;
}

@vertex
fn vs_hooked(in: VsIn, inst: InstIn) -> VsOut {
    let v = hooked_vertex(in, inst);
    var out: VsOut;
    out.clip = view.view_proj * vec4<f32>(v.position, 1.0);
    out.world_pos = v.position;
    out.normal = v.normal;
    out.uv = v.uv;
    out.base_color = v.base_color;
    out.params = v.params;
    out.emissive = inst_emissive(inst);
    out.color = v.color;
    out.value = v.value;
    return out;
}

@vertex
fn vs_shadow_hooked(in: VsIn, inst: InstIn) -> @builtin(position) vec4<f32> {
    return view.view_proj * vec4<f32>(hooked_vertex(in, inst).position, 1.0);
}

// What a game shader's `surface` function reads and changes. Filled with the standard
// material result first, so a shader only sets what it wants to change.
struct Surface {
    base_color: vec4<f32>, // linear rgb, alpha (used by blended shaders)
    metallic: f32,
    roughness: f32,
    normal: vec3<f32>,     // world space, normalized, facing the viewer
    emissive: vec3<f32>,   // light given off, added after lighting
    unlit: f32,            // > 0.5: skip lighting; the result is base_color.rgb + emissive
};

struct SurfaceIn {
    world_pos: vec3<f32>,
    normal: vec3<f32>,     // interpolated geometric normal (normalized, facing the viewer)
    uv: vec2<f32>,
    color: vec4<f32>,      // vertex color (white when the mesh has none)
    eye: vec3<f32>,        // camera position
    time: f32,             // seconds of game time (ticks times step), for animation
    value: vec4<f32>,      // the bulk copy's `BulkDraw::values` entry; zero for other draws
};

// @hooks-begin (replaced for game shaders)
fn vertex_hook(v: ptr<function, Vertex>) {}
fn surface_hook(s: ptr<function, Surface>, i: SurfaceIn) {}
// Fog distance multiplier: 0 for game shaders marked `// @no_fog` (decision 0182).
const GAME_FOG: f32 = 1.0;
// Game shaders marked `// @own_material` (decision 0994) read no image of the material and
// ignore its alpha cutoff. A constant, so the compiler takes the branches on it out.
const GAME_OWN_MATERIAL: bool = false;
// @hooks-end

const PI: f32 = 3.14159265;

// RT:BEGIN Ray tracing stubs. The ray tracing variant (raytrace.rs) replaces them, up to the
// end marker, with shaders/raytrace.wgsl; they keep the plain shader free of ray queries.
// Fraction of light reaching `p` from the sun along `l` (pixel `px` picks soft-shadow rays).
fn rt_sun(p: vec3<f32>, ng: vec3<f32>, l: vec3<f32>, px: vec2<f32>) -> f32 {
    return 1.0;
}
// 1 when nothing blocks the segment from `p` toward `l` up to `dist` (local lights).
fn rt_visible(p: vec3<f32>, ng: vec3<f32>, l: vec3<f32>, dist: f32, mask: u32) -> f32 {
    return 1.0;
}
// Light arriving at `p` along the mirror direction `r` (rgb); a = 0 when nothing was traced.
fn rt_reflect(p: vec3<f32>, ng: vec3<f32>, r: vec3<f32>, roughness: f32) -> vec4<f32> {
    return vec4<f32>(0.0);
}
// RT:END

// Tangent frame from screen-space derivatives (no tangents needed in the mesh).
// glTF normal maps use +Y toward the top of the image (decreasing v), hence -b.
// The screen derivatives `perturb_normal` needs, taken where every pixel of the quad runs:
// WGSL allows derivatives only in uniform control flow, and browsers enforce it (PLT-2,
// decision 0589), so they are taken before the branch on the material's normal-map bit.
struct NormalSlopes {
    dp1: vec3<f32>,
    dp2: vec3<f32>,
    duv1: vec2<f32>,
    duv2: vec2<f32>,
}

fn normal_slopes(p: vec3<f32>, uv: vec2<f32>) -> NormalSlopes {
    return NormalSlopes(dpdx(p), dpdy(p), dpdx(uv), dpdy(uv));
}

fn perturb_normal(n: vec3<f32>, d: NormalSlopes, sample: vec3<f32>, scale: f32) -> vec3<f32> {
    let dp1 = d.dp1;
    let dp2 = d.dp2;
    let duv1 = d.duv1;
    let duv2 = d.duv2;
    let dp2perp = cross(dp2, n);
    let dp1perp = cross(n, dp1);
    let t = dp2perp * duv1.x + dp1perp * duv2.x;
    let b = dp2perp * duv1.y + dp1perp * duv2.y;
    let len2 = max(dot(t, t), dot(b, b));
    if (len2 <= 1e-20) {
        return n;
    }
    // The two cross products assume the screen derivatives and the normal form a right-handed
    // set. They do not here (framebuffer y points down), and a back face turns it round again,
    // so the sign of the determinant puts t and b the right way in every case.
    let inv = inverseSqrt(len2) * sign(dot(dp1, dp2perp));
    var m = sample * 2.0 - 1.0;
    m = vec3<f32>(m.xy * scale, m.z);
    return normalize(t * inv * m.x - b * inv * m.y + n * m.z);
}

// Fraction of the first directional light reaching `p` (1 = lit), filtered over 3x3 taps.
// The normal offset grows with the angle between surface and light (none when the light is
// straight on, where it would only push the shadow away from its caster's base). With
// cascades (decision 0090) the first cascade whose map holds the point is used.
fn shadow_factor(p: vec3<f32>, n: vec3<f32>, l: vec3<f32>) -> f32 {
    let n_dot_l = clamp(dot(n, l), 0.0, 1.0);
    let slope = sqrt(1.0 - n_dot_l * n_dot_l);
    let count = max(lights.count.w, 1u);
    let step = lights.post.y * lights.post.z;
    // Keep the 3x3 filter inside the map before trusting a cascade.
    let margin = select(0.0, step + lights.post.y, count > 1u);
    for (var c = 0u; c < count; c = c + 1u) {
        var m = lights.shadow_view_proj;
        if (c > 0u) {
            m = lights.cascade_mats[c - 1u];
        }
        let offset = n * (lights.cascade_offsets[c] * slope);
        let clip = m * vec4<f32>(p + offset, 1.0);
        let ndc = clip.xyz / clip.w;
        let uv = vec2<f32>(ndc.x * 0.5 + 0.5, 0.5 - ndc.y * 0.5);
        if (uv.x < margin || uv.x > 1.0 - margin || uv.y < margin || uv.y > 1.0 - margin || ndc.z > 1.0 || ndc.z < 0.0) {
            continue;
        }
        var lit = 0.0;
        for (var y = -1; y <= 1; y = y + 1) {
            for (var x = -1; x <= 1; x = x + 1) {
                let o = vec2<f32>(f32(x), f32(y)) * step;
                lit += textureSampleCompareLevel(shadow_map, shadow_samp, uv + o, i32(c), ndc.z);
            }
        }
        return lit / 9.0;
    }
    return 1.0;
}

// Fraction of local light `j` reaching `p` (1 = lit). A spot light has one shadow layer; a
// point light six, one per cube face (+x, -x, +y, -y, +z, -z), picked by the major axis.
fn local_shadow_factor(j: u32, p: vec3<f32>, n: vec3<f32>, l: vec3<f32>, dist: f32) -> f32 {
    let info = lights.local_shadow[j];
    var layer = u32(info.x);
    if (lights.local_rad[j].w < -1.0) {
        let d = p - lights.local_pos[j].xyz;
        let a = abs(d);
        if (a.x >= a.y && a.x >= a.z) {
            layer = layer + select(1u, 0u, d.x > 0.0);
        } else if (a.y >= a.z) {
            layer = layer + select(3u, 2u, d.y > 0.0);
        } else {
            layer = layer + select(5u, 4u, d.z > 0.0);
        }
    }
    let n_dot_l = clamp(dot(n, l), 0.0, 1.0);
    let offset = n * (info.y * dist * (0.5 + sqrt(1.0 - n_dot_l * n_dot_l)));
    let clip = lights.shadow_mats[layer] * vec4<f32>(p + offset, 1.0);
    let ndc = clip.xyz / clip.w;
    let uv = vec2<f32>(ndc.x * 0.5 + 0.5, 0.5 - ndc.y * 0.5);
    if (clip.w <= 0.0 || uv.x < 0.0 || uv.x > 1.0 || uv.y < 0.0 || uv.y > 1.0 || ndc.z > 1.0) {
        return 1.0;
    }
    let step = info.z * info.w;
    var lit = 0.0;
    for (var y = -1; y <= 1; y = y + 1) {
        for (var x = -1; x <= 1; x = x + 1) {
            let o = vec2<f32>(f32(x), f32(y)) * step;
            lit += textureSampleCompareLevel(local_shadow_map, shadow_samp, clamp(uv + o, vec2<f32>(0.0), vec2<f32>(1.0)), i32(layer), ndc.z);
        }
    }
    return lit / 9.0;
}

// `local_shadow_factor` for a clustered light (decision 0380); the two must stay alike (the
// GPU test `the_clustered_path_draws_what_the_uniform_path_draws` compares them).
fn cluster_shadow_factor(lt: LocalLight, p: vec3<f32>, n: vec3<f32>, l: vec3<f32>, dist: f32) -> f32 {
    let info = lt.shadow;
    var layer = u32(info.x);
    if (lt.rad_cos_outer.w < -1.0) {
        let d = p - lt.pos_range.xyz;
        let a = abs(d);
        if (a.x >= a.y && a.x >= a.z) {
            layer = layer + select(1u, 0u, d.x > 0.0);
        } else if (a.y >= a.z) {
            layer = layer + select(3u, 2u, d.y > 0.0);
        } else {
            layer = layer + select(5u, 4u, d.z > 0.0);
        }
    }
    let n_dot_l = clamp(dot(n, l), 0.0, 1.0);
    let offset = n * (info.y * dist * (0.5 + sqrt(1.0 - n_dot_l * n_dot_l)));
    let clip = lights.shadow_mats[layer] * vec4<f32>(p + offset, 1.0);
    let ndc = clip.xyz / clip.w;
    let uv = vec2<f32>(ndc.x * 0.5 + 0.5, 0.5 - ndc.y * 0.5);
    if (clip.w <= 0.0 || uv.x < 0.0 || uv.x > 1.0 || uv.y < 0.0 || uv.y > 1.0 || ndc.z > 1.0) {
        return 1.0;
    }
    let step = info.z * info.w;
    var lit = 0.0;
    for (var y = -1; y <= 1; y = y + 1) {
        for (var x = -1; x <= 1; x = x + 1) {
            let o = vec2<f32>(f32(x), f32(y)) * step;
            lit += textureSampleCompareLevel(local_shadow_map, shadow_samp, clamp(uv + o, vec2<f32>(0.0), vec2<f32>(1.0)), i32(layer), ndc.z);
        }
    }
    return lit / 9.0;
}

// Equirectangular lookup: u turns around +y starting at -z, v runs from up (0) to down (1).
fn env_uv(d: vec3<f32>) -> vec2<f32> {
    let u = atan2(d.x, -d.z) / (2.0 * PI) + 0.5;
    let v = acos(clamp(d.y, -1.0, 1.0)) / PI;
    return vec2<f32>(u, v);
}

// Reflection from the captured probes whose boxes hold `p` (decision 0092): the mirror
// direction `r` is corrected for the box (it hits the box's wall, and the probe is looked up
// toward that point), and blurred to the roughness. a = weight, fading out just outside the box.
// Where boxes overlap (REN-11), the pictures are blended by how deep `p` is inside each box, so
// the nearer probe counts more; a point in one box reads it exactly as before.
fn probe_reflection(p: vec3<f32>, r: vec3<f32>, roughness: f32) -> vec4<f32> {
    var sum = vec3<f32>(0.0);
    var weights = 0.0;
    var first = vec4<f32>(0.0);
    var found = 0u;
    let count = min(u32(lights.env.w), 16u);
    for (var i = 0u; i < count; i = i + 1u) {
        let c = lights.probe_pos[i];
        let e = lights.probe_ext[i].xyz;
        let d = p - c.xyz;
        // Full weight inside the box, fading to none a margin outside it (so a floor or wall
        // on the box's face is fully covered).
        let margin = 0.1 * min(min(e.x, e.y), e.z) + 0.05;
        if (c.w < 0.5 || any(abs(d) > e + vec3<f32>(margin))) {
            continue;
        }
        let inv = 1.0 / select(r, vec3<f32>(1e-6), abs(r) < vec3<f32>(1e-6));
        let far = max((e - d) * inv, (-e - d) * inv);
        let t = min(min(far.x, far.y), far.z);
        let dir = normalize(d + r * max(t, 0.0));
        let edge = min(min(e.x - abs(d.x), e.y - abs(d.y)), e.z - abs(d.z));
        let w = clamp(1.0 + edge / margin, 0.0, 1.0);
        let level = roughness * lights.env.y;
        let rgb = textureSampleLevel(probe_tex, env_samp, env_uv(dir), i32(i), level).rgb;
        if (found == 0u) {
            first = vec4<f32>(rgb, w);
        }
        found = found + 1u;
        // Depth inside the box, 0 at a face and 1 at the centre; a little for the margin.
        let depth = max(1.0 - max(max(abs(d.x) / e.x, abs(d.y) / e.y), abs(d.z) / e.z), 0.01) * w;
        sum = sum + rgb * depth;
        weights = weights + depth;
        first.a = max(first.a, w);
    }
    if (found <= 1u) {
        return first;
    }
    return vec4<f32>(sum / weights, first.a);
}

// Light a white diffuse surface at `p` facing `n` reflects, from the baked probe grid
// (REN-11, decision 0398): three trilinear reads (one per colour) of four L1 numbers, a + b.n.
// a = weight: 1 inside the grid, fading to 0 one probe spacing outside it.
fn grid_light(p: vec3<f32>, n: vec3<f32>) -> vec4<f32> {
    let size = lights.grid_size.xyz;
    let f = (p - lights.grid_min.xyz) / lights.grid_min.w;
    let fc = clamp(f, vec3<f32>(0.0), size - vec3<f32>(1.0));
    let w = clamp(1.0 - length(f - fc), 0.0, 1.0);
    if (w <= 0.0) {
        return vec4<f32>(0.0);
    }
    // Texel centres of the red block; green and blue sit one and two blocks along x.
    let texels = vec3<f32>(size.x * 3.0, size.y, size.z);
    let uvw = (fc + vec3<f32>(0.5)) / texels;
    let block = vec3<f32>(size.x / texels.x, 0.0, 0.0);
    let dir = vec4<f32>(1.0, n);
    let r = textureSampleLevel(light_grid, env_samp, uvw, 0.0);
    let g = textureSampleLevel(light_grid, env_samp, uvw + block, 0.0);
    let b = textureSampleLevel(light_grid, env_samp, uvw + 2.0 * block, 0.0);
    return vec4<f32>(max(vec3<f32>(dot(r, dir), dot(g, dir), dot(b, dir)), vec3<f32>(0.0)), w);
}

// Irradiance / PI from the environment's nine spherical harmonics coefficients.
fn sh_irradiance(n: vec3<f32>) -> vec3<f32> {
    let c = lights.sh;
    let r = c[0].rgb * 0.282095
        + c[1].rgb * 0.488603 * n.y + c[2].rgb * 0.488603 * n.z + c[3].rgb * 0.488603 * n.x
        + c[4].rgb * 1.092548 * n.x * n.y + c[5].rgb * 1.092548 * n.y * n.z
        + c[6].rgb * 0.315392 * (3.0 * n.z * n.z - 1.0)
        + c[7].rgb * 1.092548 * n.x * n.z + c[8].rgb * 0.546274 * (n.x * n.x - n.y * n.y);
    return max(r, vec3<f32>(0.0));
}

// Split-sum environment BRDF, analytic fit (Karis, "Physically based shading on mobile").
fn env_brdf(f0: vec3<f32>, roughness: f32, n_dot_v: f32) -> vec3<f32> {
    let c0 = vec4<f32>(-1.0, -0.0275, -0.572, 0.022);
    let c1 = vec4<f32>(1.0, 0.0425, 1.04, -0.04);
    let r = roughness * c0 + c1;
    let a004 = min(r.x * r.x, exp2(-9.28 * n_dot_v)) * r.x + r.y;
    let ab = vec2<f32>(-1.04, 1.04) * a004 + r.zw;
    return f0 * ab.x + ab.y;
}

// GGX specular plus Lambert diffuse for one light arriving from direction `l`.
fn shade(n: vec3<f32>, v: vec3<f32>, l: vec3<f32>, base: vec3<f32>, f0: vec3<f32>, metallic: f32, a2: f32) -> vec3<f32> {
    let n_dot_l = max(dot(n, l), 0.0);
    let n_dot_v = max(dot(n, v), 1e-4);
    let h = normalize(v + l);
    let n_dot_h = max(dot(n, h), 0.0);
    let v_dot_h = max(dot(v, h), 0.0);
    let d_den = n_dot_h * n_dot_h * (a2 - 1.0) + 1.0;
    let d = a2 / (PI * d_den * d_den);
    let vis = 0.5 / (n_dot_l * sqrt(n_dot_v * n_dot_v * (1.0 - a2) + a2)
                   + n_dot_v * sqrt(n_dot_l * n_dot_l * (1.0 - a2) + a2));
    let f = f0 + (1.0 - f0) * pow(1.0 - v_dot_h, 5.0);
    let diffuse = (1.0 - f) * (1.0 - metallic) * base / PI;
    return (diffuse + d * vis * f) * n_dot_l * PI;
}

// Filmic curve (Narkowicz's fit of ACES): keeps mid-tones, rolls highlights off to white.
fn tonemap(c: vec3<f32>) -> vec3<f32> {
    let x = max(c, vec3<f32>(0.0));
    return clamp((x * (2.51 * x + 0.03)) / (x * (2.43 * x + 0.59) + 0.14), vec3<f32>(0.0), vec3<f32>(1.0));
}

// Light from local light `j` reaching `p` before the surface's angle: inverse-square
// falloff windowed to zero at the range, the spot cone, and the light's shadow map at its
// strength (decision 0381). `l`
// points from `p` toward the light, `dist2` is the squared distance.
fn local_attenuation(j: u32, p: vec3<f32>, n_geo: vec3<f32>, l: vec3<f32>, dist2: f32) -> f32 {
    let range = lights.local_pos[j].w;
    let ratio = dist2 / (range * range);
    let window = clamp(1.0 - ratio * ratio, 0.0, 1.0);
    var atten = window * window / dist2;
    let cos_outer = lights.local_rad[j].w;
    if (cos_outer >= -1.0) {
        let cos_inner = lights.local_dir[j].w;
        let cd = dot(-l, lights.local_dir[j].xyz);
        atten = atten * smoothstep(cos_outer, cos_inner, cd);
    }
    if (atten > 0.0 && lights.local_shadow[j].x >= 0.0) {
        var shadow = local_shadow_factor(j, p, n_geo, l, sqrt(dist2));
        // Shadow strength (decision 0381): below 1 only when lights compete for maps.
        let strength = lights.local_fade[j / 4u][j % 4u];
        if (strength < 1.0) {
            shadow = 1.0 - strength * (1.0 - shadow);
        }
        atten = atten * shadow;
    }
    return atten;
}

// `local_attenuation` for a clustered light (decision 0380). The uniform path keeps its own
// copy reading the arrays directly, so scenes with 16 or fewer lights compile and cost as
// before; the GPU test `the_clustered_path_draws_what_the_uniform_path_draws` keeps the two
// alike.
fn cluster_attenuation(lt: LocalLight, p: vec3<f32>, n_geo: vec3<f32>, l: vec3<f32>, dist2: f32) -> f32 {
    let range = lt.pos_range.w;
    let ratio = dist2 / (range * range);
    let window = clamp(1.0 - ratio * ratio, 0.0, 1.0);
    var atten = window * window / dist2;
    let cos_outer = lt.rad_cos_outer.w;
    if (cos_outer >= -1.0) {
        let cos_inner = lt.dir_cos_inner.w;
        let cd = dot(-l, lt.dir_cos_inner.xyz);
        atten = atten * smoothstep(cos_outer, cos_inner, cd);
    }
    if (atten > 0.0 && lt.shadow.x >= 0.0) {
        var shadow = cluster_shadow_factor(lt, p, n_geo, l, sqrt(dist2));
        if (lt.extra.x < 1.0) {
            shadow = 1.0 - lt.extra.x * (1.0 - shadow);
        }
        atten = atten * shadow;
    }
    return atten;
}

// The clustered list for world point `p` in this view (decision 0380): first index into
// `cluster_words` and count. The cell comes from the point's screen position and depth, so
// render scale, foveation and both eyes need nothing more.
fn cluster_list(p: vec3<f32>) -> vec2<u32> {
    let cell = grid_cell(p);
    if (cell < 0) {
        return vec2<u32>(0u);
    }
    let w = cluster_words[u32(cell)];
    return vec2<u32>(w >> 8u, w & 255u);
}

// The grid cell of world point `p` in this view (decision 0380), or -1 without a grid. The
// light and decal lists share it.
fn grid_cell(p: vec3<f32>) -> i32 {
    let g = view.cluster;
    if (g.w < 0.5) {
        return -1;
    }
    let c = view.view_proj * vec4<f32>(p, 1.0);
    let ndc = c.xy / c.w;
    let tiles = vec2<f32>(f32(TILES_X), f32(TILES_Y));
    let t = clamp(vec2<i32>(floor((ndc * 0.5 + 0.5) * tiles)), vec2<i32>(0), vec2<i32>(tiles) - 1);
    var slice = 0;
    if (g.w > 1.5) {
        slice = clamp(i32(floor(log2(max(c.w, 1e-4)) * g.y + g.z)), 0, i32(g.w) - 1);
    }
    return i32(u32(g.x) + (u32(slice) * TILES_Y + u32(t.y)) * TILES_X + u32(t.x));
}

// sRGB-encoded colour to linear (decal colour layers are stored as plain bytes).
fn decal_linear(c: vec3<f32>) -> vec3<f32> {
    return select(pow((c + 0.055) / 1.055, vec3<f32>(2.4)), c / 12.92, c <= vec3<f32>(0.04045));
}

// Decals (REN-7, decision 0391): the marks whose boxes hold `p`, oldest first so a newer one
// lies on top, change base colour, normal and roughness by their alpha. `geo` is the
// geometric normal facing the viewer; `dp` the position's change to the next pixel across
// and down, taken where every pixel of the quad still runs, for the image's mip level.
fn apply_decals(s: ptr<function, Surface>, p: vec3<f32>, geo: vec3<f32>, dp: mat2x3<f32>) {
    let cell = grid_cell(p);
    if (cell < 0) {
        return;
    }
    let w = decal_words[u32(cell)];
    let first = w >> 8u;
    let q = vec4<f32>(p, 1.0);
    for (var k = w & 255u; k > 0u; k = k - 1u) {
        let d = decals[decal_words[first + k - 1u]];
        let local = vec3<f32>(dot(d.inv[0], q), dot(d.inv[1], q), dot(d.inv[2], q));
        if (any(abs(local) > vec3<f32>(0.5))) {
            continue;
        }
        // Surfaces facing away from the projection, or edge-on to it, fade out (no smears
        // down the sides of the box); so do the box's near and far ends.
        var a = d.axis_x.w * smoothstep(0.05, 0.35, dot(geo, d.axis_y.xyz))
            * (1.0 - smoothstep(0.3, 0.5, abs(local.y)));
        if (a <= 0.0) {
            continue;
        }
        // Image top toward the box's -z.
        let uv = local.xz + 0.5;
        let gx = vec2<f32>(dot(d.inv[0].xyz, dp[0]), dot(d.inv[2].xyz, dp[0]));
        let gy = vec2<f32>(dot(d.inv[0].xyz, dp[1]), dot(d.inv[2].xyz, dp[1]));
        let c = textureSampleGrad(decal_images, decal_samp, uv, i32(d.layers.x), gx, gy);
        a = a * c.a;
        if (a <= 0.0) {
            continue;
        }
        (*s).base_color = vec4<f32>(mix((*s).base_color.rgb, decal_linear(c.rgb), a), (*s).base_color.a);
        if (d.axis_y.w >= 0.0) {
            (*s).roughness = mix((*s).roughness, d.axis_y.w, a);
        }
        if (d.layers.y >= 0.0) {
            let m = textureSampleGrad(decal_images, decal_samp, uv, i32(d.layers.y), gx, gy).xyz * 2.0 - 1.0;
            let n = (*s).normal;
            let t = normalize(d.axis_x.xyz - n * dot(n, d.axis_x.xyz));
            // Toward the image's top.
            let b = cross(n, t);
            (*s).normal = normalize(mix(n, normalize(t * m.x + b * m.y + n * m.z), a));
        }
    }
}

// Light `k` of a clustered list.
fn cluster_light(list: vec2<u32>, k: u32) -> LocalLight {
    return cluster_lights[cluster_words[list.x + k]];
}

// Diffuse and specular light from one clustered light on the standard material.
fn local_light_lit(lt: LocalLight, p: vec3<f32>, ng: vec3<f32>, n: vec3<f32>, v: vec3<f32>, base: vec3<f32>, f0: vec3<f32>, metallic: f32, a2: f32) -> vec3<f32> {
    let to_light = lt.pos_range.xyz - p;
    let dist2 = max(dot(to_light, to_light), 1e-4);
    let l = to_light * inverseSqrt(dist2);
    var atten = cluster_attenuation(lt, p, ng, l, dist2);
    if (atten > 0.0 && (lights.count.z & FLAG_RT_SHADOWS) != 0u) {
        // Mask 1: models holding a shadow-casting lamp do not block lamps (decision 0065).
        atten = atten * rt_visible(p, ng, l, sqrt(dist2), 1u);
    }
    if (atten > 0.0) {
        return shade(n, v, l, base, f0, metallic, a2) * lt.rad_cos_outer.rgb * atten;
    }
    return vec3<f32>(0.0);
}

// Plain Lambert from one clustered light (no specular).
fn local_light_lambert(lt: LocalLight, p: vec3<f32>, n: vec3<f32>, n_geo: vec3<f32>) -> vec3<f32> {
    let to_light = lt.pos_range.xyz - p;
    let dist2 = max(dot(to_light, to_light), 1e-4);
    let l = to_light * inverseSqrt(dist2);
    let n_dot_l = max(dot(n, l), 0.0);
    if (n_dot_l > 0.0) {
        return lt.rad_cos_outer.rgb * (cluster_attenuation(lt, p, n_geo, l, dist2) * n_dot_l);
    }
    return vec3<f32>(0.0);
}

// ---- clouds (REN-14, decision 0408) ----
// One layer from `lights.cloud.x` up `lights.cloud.y` metres. Its cover per place is the
// square `cloud_cover` (bilinear, clamped at its edges); its shape is value noise in four
// octaves that tiles every CLOUD_FEATURE * CLOUD_WRAP metres, so the offset in `cloud.zw`
// (absolute place plus drift) is kept below that on the CPU and f32 never loses the detail.
const CLOUD_FEATURE: f32 = 3000.0; // metres per lattice cell of the first octave
const CLOUD_WRAP: i32 = 64;        // lattice cells per period of the first octave
const CLOUD_SIGMA: f32 = 0.004;    // light lost per metre through full cloud

fn cloud_hash(x: i32, y: i32) -> f32 {
    var h = u32(x) * 374761393u + u32(y) * 668265263u;
    h = (h ^ (h >> 13u)) * 1274126177u;
    h = h ^ (h >> 16u);
    return f32(h & 0xffffu) / 65535.0;
}

// Value noise 0 to 1 at lattice place `p`, repeating every `wrap` cells.
fn cloud_value(p: vec2<f32>, wrap: i32) -> f32 {
    let i = floor(p);
    let f = p - i;
    let u = f * f * (3.0 - 2.0 * f);
    let x0 = ((i32(i.x) % wrap) + wrap) % wrap;
    let y0 = ((i32(i.y) % wrap) + wrap) % wrap;
    let x1 = (x0 + 1) % wrap;
    let y1 = (y0 + 1) % wrap;
    let a = mix(cloud_hash(x0, y0), cloud_hash(x1, y0), u.x);
    let b = mix(cloud_hash(x0, y1), cloud_hash(x1, y1), u.x);
    return mix(a, b, u.y);
}

// The layer's shape at a place on the XZ plane, 0 to 1, from the first `octaves` octaves
// (4 for what is seen, 2 where only the broad shape matters: shade and light through it).
fn cloud_noise(xz: vec2<f32>, octaves: i32) -> f32 {
    var p = (xz + lights.cloud.zw) / CLOUD_FEATURE;
    var wrap = CLOUD_WRAP;
    var amp = 0.5;
    var sum = 0.0;
    var total = 0.0;
    for (var o = 0; o < octaves; o = o + 1) {
        total = total + amp;
        sum = sum + amp * cloud_value(p, wrap);
        // Whole-cell shifts keep each octave tiling with the same period.
        p = p * 2.0 + vec2<f32>(17.0, 29.0);
        wrap = wrap * 2;
        amp = amp * 0.5;
    }
    return sum / total;
}

fn cloud_cover_cell(x: i32, y: i32) -> f32 {
    let n = i32(lights.cloud_grid.w);
    let k = u32(clamp(y, 0, n - 1) * n + clamp(x, 0, n - 1));
    return lights.cloud_cover[k / 4u][k % 4u];
}

// Cover at a place, 0 to 1, between the cells' centres.
fn cloud_cover_at(xz: vec2<f32>) -> f32 {
    let g = (xz - lights.cloud_grid.xy) / lights.cloud_grid.z - 0.5;
    let i = floor(g);
    let f = g - i;
    let x = i32(i.x);
    let y = i32(i.y);
    let a = mix(cloud_cover_cell(x, y), cloud_cover_cell(x + 1, y), f.x);
    let b = mix(cloud_cover_cell(x, y + 1), cloud_cover_cell(x + 1, y + 1), f.x);
    return mix(a, b, f.y);
}

// How much cloud is over a place, 0 (clear) to 1 (full depth of the layer), from
// `octaves` octaves of the shape.
fn cloud_density(xz: vec2<f32>, octaves: i32) -> f32 {
    let c = cloud_cover_at(xz);
    if (c <= 0.0) {
        return 0.0;
    }
    // More cover lowers the bar the noise must pass; full cover fills the whole sky.
    let edge = mix(0.75, 0.2, c);
    let shape = smoothstep(edge - 0.06, edge + 0.1, cloud_noise(xz, octaves));
    return max(shape * smoothstep(0.0, 0.1, c), smoothstep(0.9, 1.0, c));
}

// Share of the main light, travelling toward `l` (normalized, toward the light), that comes
// through the cloud layer to world point `p`: 1 without clouds, above the layer's middle or
// with the light at the horizon. Scattered light keeps a shaded place from going black.
//
// Each branch only finds where the light's ray meets the layer's middle and how steep it is
// there; the far layer's density is read at one call site after them. A shader compiler that
// inlines every call (FXC, Windows' default for DX12) would otherwise copy that density, the
// biggest piece of the lit shader, once per branch.
// Round worlds (REN-20, decision 0654): up to two, each with its own faces in the far grid.
// A place belongs to the world whose ground is nearest it; the shell pass sets `cloud_sel`
// to the world it is drawing (-1: by place).
var<private> cloud_sel: i32 = -1;

fn cloud_round() -> bool {
    return lights.cloud_planet.w > 0.0;
}

fn cloud_world_at(i: i32) -> vec4<f32> {
    if (i == 1) {
        return lights.cloud_planet2;
    }
    return lights.cloud_planet;
}

fn cloud_world_index(p: vec3<f32>) -> i32 {
    if (cloud_sel >= 0) {
        return cloud_sel;
    }
    if (lights.cloud_planet2.w <= 0.0) {
        return 0;
    }
    let a = length(p - lights.cloud_planet.xyz) - lights.cloud_planet.w;
    let b = length(p - lights.cloud_planet2.xyz) - lights.cloud_planet2.w;
    return select(0, 1, b < a);
}

fn cloud_shade(p: vec3<f32>, l: vec3<f32>) -> f32 {
    if ((lights.count.z & FLAG_CLOUDS) == 0u) {
        return 1.0;
    }
    var at = p;
    var slope = l.y;
    var d = 0.0;
    var far = true;
    if (cloud_round()) {
        // Round a world: the sun's ray from `p` meets the shell's middle sphere.
        let pl = cloud_world_at(cloud_world_index(p));
        let q = p - pl.xyz;
        let r = length(q);
        let up = q / max(r, 1e-3);
        slope = dot(up, l);
        let mid = pl.w + lights.cloud.x + 0.5 * lights.cloud.y;
        if (slope <= 0.02 || r >= mid) {
            return 1.0;
        }
        let b = dot(q, l);
        let s = -b + sqrt(max(b * b - (r - mid) * (r + mid), 0.0));
        at = p + l * s;
    } else {
        if (l.y <= 0.02) {
            return 1.0;
        }
        let mid = lights.cloud.x + 0.5 * lights.cloud.y;
        if (p.y >= mid) {
            return 1.0;
        }
        let xz = p.xz + l.xz * ((mid - p.y) / l.y);
        at = vec3<f32>(xz.x, mid, xz.y);
        if (lights.cloud_far.w <= 0.0) {
            d = cloud_density(xz, 2);
            far = false;
        }
    }
    if (far) {
        d = cloud_density_lod(at, cloud_shadow_detail(p));
    }
    let through = exp(-d * lights.cloud.y * CLOUD_SIGMA / max(slope, 0.25));
    return 1.0 - 0.8 * (1.0 - through);
}

// ---- the layer far off and round a world (REN-16, decision 0598) ----
// Past the cover square, cover and rain come from the far grid (`cloud_far_cells`: cells of
// `cloud_far.z` metres round the camera on flat ground, or the six faces of a round world side
// by side). On a round world the layer is a shell from `cloud_planet.w + cloud.x` out from the
// centre, its shape 3D value noise on the shell.
const CLOUD_RAIN_STEP: f32 = 0.02; // mm/h per step of a far cell's rain (clouds.rs)

// Cover 0 to 1 and rain in mm/h (negative: snow) of far cell (x, y) of world `wi`'s grid (0
// on flat ground), clamped to the grid.
fn cloud_far_cell(x: i32, y: i32, wi: i32) -> vec2<f32> {
    var cols = i32(lights.cloud_far.w);
    var rows = i32(lights.cloud_far_size.x);
    var start = 0;
    if (wi == 1) {
        // The second world's faces follow the first's, at their own size.
        start = cols * rows;
        rows = i32(lights.cloud_far_size.z);
        cols = 6 * rows;
    }
    let k = u32(start + clamp(y, 0, rows - 1) * cols + clamp(x, 0, cols - 1));
    let w = cloud_far_cells[k / 4u][k % 4u];
    return vec2<f32>(f32(w & 0xffffu) / 65535.0, f32(bitcast<i32>(w) >> 16u) * CLOUD_RAIN_STEP);
}

// A smooth offset of up to a far cell each way at `g` (in far cells), so the field's edges
// seen from far off are not the grid's straight steps.
fn cloud_warp(g: vec3<f32>) -> vec2<f32> {
    let p = g * 0.6;
    return 1.8 * (vec2<f32>(cloud_value3(p), cloud_value3(p + vec3<f32>(31.0, 17.0, 5.0))) - 0.5);
}

fn cloud_hash3(p: vec3<i32>) -> f32 {
    var h = u32(p.x) * 374761393u + u32(p.y) * 668265263u + u32(p.z) * 2246822519u;
    h = (h ^ (h >> 13u)) * 1274126177u;
    h = h ^ (h >> 16u);
    return f32(h & 0xffffu) / 65535.0;
}

// Value noise 0 to 1 at lattice place `p` in three dimensions (round worlds: no repeat).
fn cloud_value3(p: vec3<f32>) -> f32 {
    let i = floor(p);
    let f = p - i;
    let u = f * f * (3.0 - 2.0 * f);
    let c = vec3<i32>(i);
    let a = mix(
        mix(cloud_hash3(c), cloud_hash3(c + vec3<i32>(1, 0, 0)), u.x),
        mix(cloud_hash3(c + vec3<i32>(0, 1, 0)), cloud_hash3(c + vec3<i32>(1, 1, 0)), u.x),
        u.y,
    );
    let b = mix(
        mix(cloud_hash3(c + vec3<i32>(0, 0, 1)), cloud_hash3(c + vec3<i32>(1, 0, 1)), u.x),
        mix(cloud_hash3(c + vec3<i32>(0, 1, 1)), cloud_hash3(c + vec3<i32>(1, 1, 1)), u.x),
        u.y,
    );
    return mix(a, b, u.z);
}

// The layer's shape at a place, 0 to 1, with `k` octaves of detail (0 to 4, fractions fade
// the last one in): flat ground the tiling noise of REN-14 on XZ, a round world 3D noise of
// the place relative to the centre. Octaves left out count as their mean, 0.5.
fn cloud_noise_lod(p: vec3<f32>, k: f32) -> f32 {
    let round = cloud_round();
    var p2 = (p.xz + lights.cloud.zw) / CLOUD_FEATURE;
    var p3 = (p - cloud_world_at(cloud_world_index(p)).xyz) / CLOUD_FEATURE;
    var wrap = CLOUD_WRAP;
    var amp = 0.5;
    var sum = 0.0;
    var total = 0.0;
    // Four octaves, the count read from the uniform (`cloud_far_size.y`, always 4) so the
    // compiler keeps one loop body: unrolled, the 3D and 2D noise were copied four times each,
    // which FXC (DX12 on Windows) took seconds to build into every lit pipeline.
    let octaves = i32(lights.cloud_far_size.y);
    for (var o = 0; o < octaves; o = o + 1) {
        total = total + amp;
        let w = clamp(k - f32(o), 0.0, 1.0);
        var v = 0.5;
        if (w > 0.0) {
            if (round) {
                v = mix(0.5, cloud_value3(p3), w);
            } else {
                v = mix(0.5, cloud_value(p2, wrap), w);
            }
        }
        sum = sum + amp * v;
        p2 = p2 * 2.0 + vec2<f32>(17.0, 29.0);
        p3 = p3 * 2.0 + vec3<f32>(17.0, 29.0, 41.0);
        wrap = wrap * 2;
        amp = amp * 0.5;
    }
    return sum / total;
}

// Density 0 to 1 from cover `c` and shape noise `n`, as `cloud_density` makes it.
fn cloud_shape(c: f32, n: f32) -> f32 {
    if (c <= 0.0) {
        return 0.0;
    }
    let edge = mix(0.75, 0.2, c);
    let shape = smoothstep(edge - 0.06, edge + 0.1, n);
    return max(shape * smoothstep(0.0, 0.1, c), smoothstep(0.9, 1.0, c));
}

// Cover and rain at place `p` in the view's frame, flat ground or round world. `warp` bends
// the far grid's edges (for the layer's look; shafts and shadows far off do without).
//
// Flat ground: the cover square where it reaches (blended into the far grid over its outer
// cells), the far grid past it; rain only from the far grid. Round a world: over direction
// `q` from the centre, the face it is on (the axis it is longest along, as `round::face_of`),
// the equal-angle place on it, and the face's cells in the strip, read bilinearly inside the
// face. The two kinds only differ in where on the grid a place is; the warp and the four cell
// reads are written once, so a compiler that inlines every call (FXC) copies them once.
fn cloud_cover_any(p: vec3<f32>, warp: bool) -> vec2<f32> {
    let round = cloud_round();
    if (!round && lights.cloud_far.w <= 0.0) {
        return vec2<f32>(cloud_cover_at(p.xz), 0.0);
    }
    var wi = 0;
    // `g`: the place in far cells; `w`: where the warp's noise is read for it.
    var g: vec2<f32>;
    var w: vec3<f32>;
    var face = 0;
    var rows = lights.cloud_far_size.x;
    if (round) {
        wi = cloud_world_index(p);
        if (wi == 1) {
            rows = lights.cloud_far_size.z;
        }
    }
    // A face's own cells; on a round world each face has a ring of its neighbours' round them.
    let n = rows - 2.0;
    if (round) {
        let q = p - cloud_world_at(wi).xyz;
        let a = abs(q);
        var nn = q.x;
        var u = q.z;
        var v = q.y;
        if (a.x >= a.y && a.x >= a.z) {
            if (q.x < 0.0) {
                face = 1;
                nn = -q.x;
                u = -q.z;
            }
        } else if (a.y >= a.z) {
            face = 2;
            nn = q.y;
            u = q.x;
            v = q.z;
            if (q.y < 0.0) {
                face = 3;
                nn = -q.y;
                v = -q.z;
            }
        } else {
            face = 4;
            nn = q.z;
            u = -q.x;
            v = q.y;
            if (q.z < 0.0) {
                face = 5;
                nn = -q.z;
                u = q.x;
            }
        }
        // In cells of the face's block, the ring's first cell at 0.
        g = (vec2<f32>(atan2(u, nn), atan2(v, nn)) / (0.5 * PI) + 0.5) * n + 0.5;
        w = q / max(length(q), 1.0) * n;
    } else {
        g = (p.xz - lights.cloud_far.xy) / lights.cloud_far.z - 0.5;
        w = vec3<f32>(p.x, 0.0, p.z) / lights.cloud_far.z;
    }
    if (warp) {
        g = g + cloud_warp(w);
    }
    // The four cells round `g`: inside the face's block on a round world (its ring holds the
    // cells across the edges, so an edge blends as inside a face), else clamped by
    // `cloud_far_cell` to the grid.
    var x0: i32;
    var x1: i32;
    var y0: i32;
    var y1: i32;
    var f: vec2<f32>;
    if (round) {
        let gc = clamp(g, vec2<f32>(0.0), vec2<f32>(rows - 1.0));
        let i = floor(gc);
        f = gc - i;
        let b = i32(rows);
        x0 = face * b + i32(i.x);
        x1 = face * b + min(i32(i.x) + 1, b - 1);
        y0 = i32(i.y);
        y1 = min(y0 + 1, b - 1);
    } else {
        let i = floor(g);
        f = g - i;
        x0 = i32(i.x);
        x1 = x0 + 1;
        y0 = i32(i.y);
        y1 = y0 + 1;
    }
    let cell = mix(
        mix(cloud_far_cell(x0, y0, wi), cloud_far_cell(x1, y0, wi), f.x),
        mix(cloud_far_cell(x0, y1, wi), cloud_far_cell(x1, y1, wi), f.x),
        f.y,
    );
    if (round) {
        return cell;
    }
    let gn = lights.cloud_grid.w;
    let s = (p.xz - lights.cloud_grid.xy) / lights.cloud_grid.z;
    let edge = min(min(s.x, s.y), min(gn - s.x, gn - s.y));
    let near = clamp((edge - 1.0) * 0.5, 0.0, 1.0);
    if (near <= 0.0) {
        return cell;
    }
    return vec2<f32>(mix(cell.x, cloud_cover_at(p.xz), near), cell.y);
}

// Density at place `p` with `k` octaves of detail. Without detail (seen from far off) it is the
// share of the cell the noise would fill, so cloud fades into its field's cells, not to clear.
fn cloud_density_lod(p: vec3<f32>, k: f32) -> f32 {
    return cloud_density_cover(p, k, cloud_cover_any(p, true).x);
}

// `cloud_density_lod` with the cover `c` already read (nearby places share a cell's cover).
fn cloud_density_cover(p: vec3<f32>, k: f32, c: f32) -> f32 {
    if (c <= 0.0) {
        return 0.0;
    }
    let detailed = cloud_shape(c, cloud_noise_lod(p, k));
    if (k >= 1.0) {
        return detailed;
    }
    return mix(cloud_share(c), detailed, max(k, 0.0));
}

// The share of a place with cover `c` that the shape fills, 0 to 1: what a field's cell looks
// like from too far off for its noise.
fn cloud_share(c: f32) -> f32 {
    let edge = mix(0.75, 0.2, c);
    return max(clamp((0.5 - edge) / 0.35 + 0.5, 0.0, 1.0) * smoothstep(0.0, 0.1, c), smoothstep(0.9, 1.0, c));
}

// Octaves of the shadow's shape at a place seen by this view, 0 to 2: as the shell picks
// them, from how wide a pixel is there, so far ground gets the cells' mean, not speckle.
fn cloud_shadow_detail(p: vec3<f32>) -> f32 {
    let a = view.inv_view_proj * vec4<f32>(0.0, 0.0, 1.0, 1.0);
    let b = view.inv_view_proj * vec4<f32>(0.0, 2.0 * view.viewport.w, 1.0, 1.0);
    let ray = a.xyz / a.w - view.eye.xyz;
    let side = b.xyz / b.w - a.xyz / a.w;
    let foot = max(distance(p, view.eye.xyz) * length(side) / max(length(ray), 1e-3), 1.0);
    return clamp(log2(1500.0 / foot), 0.0, 2.0);
}

// How wet surfaces look under rain, 0 (dry) to 1 (soaked), for shaders that darken or gloss
// what is wet (REN-14, decision 0409). 0 without `Precipitation`, under snow, and indoors
// too: it is the weather's, not the place's.
fn weather_wetness() -> f32 {
    return lights.weather.x;
}

// Lights for a game's own lighting model (decision 0706). A `surface` function that sets
// `unlit` reads the scene's lights through these and nothing else, so a change to how the
// engine stores lights changes these functions, not the games. Fragment stage only.

// Direction from a surface toward the main (first directional) light; zero when there is none.
fn main_light_direction() -> vec3<f32> {
    if (lights.count.x == 0u) {
        return vec3<f32>(0.0);
    }
    return -normalize(lights.direction[0].xyz);
}

// The main light's color times its illuminance (1.0 lights a white surface facing it to 1.0);
// zero when there is none.
fn main_light_color() -> vec3<f32> {
    if (lights.count.x == 0u) {
        return vec3<f32>(0.0);
    }
    return lights.radiance[0].rgb;
}

// Fraction of the main light reaching world point `p` with geometric normal `n` (1 = lit):
// its shadow map when shadows are on, times the shade of a cloud layer (REN-14), else 1.
// Ray-traced shadows are not included.
fn main_light_shadow(p: vec3<f32>, n: vec3<f32>) -> f32 {
    if (lights.count.x == 0u) {
        return 1.0;
    }
    var s = cloud_shade(p, main_light_direction());
    if ((lights.count.z & FLAG_SHADOWS) != 0u) {
        s = s * shadow_factor(p, n, main_light_direction());
    }
    return s;
}

// Light from the sky and surroundings arriving on a surface facing `n` (no shadowing), as the
// standard material uses it: albedo times this is the diffuse ambient.
fn sky_light(n: vec3<f32>) -> vec3<f32> {
    let flags = lights.count.z;
    if ((flags & FLAG_ENV) != 0u) {
        return lights.env.x * sh_irradiance(n);
    }
    if ((flags & FLAG_SKY) != 0u) {
        return mix(lights.ground.rgb, lights.ambient.rgb, n.y * 0.5 + 0.5);
    }
    return lights.ambient.rgb;
}

// Every point and spot light on world point `p` with shading normal `n` and geometric normal
// `n_geo`, as plain Lambert (no specular): albedo times this is their diffuse light.
fn local_light_diffuse(p: vec3<f32>, n: vec3<f32>, n_geo: vec3<f32>) -> vec3<f32> {
    var sum = vec3<f32>(0.0);
    for (var j = 0u; j < min(lights.count.y, MAX_LOCAL); j = j + 1u) {
        let to_light = lights.local_pos[j].xyz - p;
        let dist2 = max(dot(to_light, to_light), 1e-4);
        let l = to_light * inverseSqrt(dist2);
        let n_dot_l = max(dot(n, l), 0.0);
        if (n_dot_l > 0.0) {
            sum += lights.local_rad[j].rgb * (local_attenuation(j, p, n_geo, l, dist2) * n_dot_l);
        }
    }
    if ((lights.count.z & FLAG_CLUSTERS) != 0u) {
        let list = cluster_list(p);
        for (var k = 0u; k < list.y; k = k + 1u) {
            sum += local_light_lambert(cluster_light(list, k), p, n, n_geo);
        }
    }
    return sum;
}

// Depth prepass (decision 0093): no color, only depth.
@fragment
fn fs_depth() {}

// Texture coordinates of an entity's own textures (decision 0401): in world tiling, the
// world position projected along the axis the surface faces most, one repeat per `metres`
// (v grows downward on walls, as in images); then tiling and offset.
fn surface_uv(uv: vec2<f32>, p: vec3<f32>, n: vec3<f32>) -> vec2<f32> {
    var base = uv;
    let metres = material.surface.x;
    if (metres > 0.0) {
        let a = abs(n);
        if (a.y >= a.x && a.y >= a.z) {
            base = p.xz;
        } else if (a.x >= a.z) {
            base = vec2<f32>(p.z, -p.y);
        } else {
            base = vec2<f32>(p.x, -p.y);
        }
        base = base / metres;
    }
    return transform_uv(base);
}

// Tiling, then rotation about the origin, then offset (`KHR_texture_transform` order, with
// the rotation its example draws; decision 0385).
fn transform_uv(uv: vec2<f32>) -> vec2<f32> {
    let t = uv * material.uv.xy;
    let angle = material.surface.w;
    if (angle == 0.0) {
        return t + material.uv.zw;
    }
    let c = cos(angle);
    let s = sin(angle);
    return vec2<f32>(c * t.x + s * t.y, c * t.y - s * t.x) + material.uv.zw;
}

@fragment
fn fs_main(in: VsOut, @builtin(front_facing) front: bool) -> @location(0) vec4<f32> {
    return lit_pixel(in, front, false);
}

// Cut-out materials under multisampling with `AntiAliasing.cutouts` (REN-2, decision 0384):
// the pipeline turns the returned alpha into sample coverage, so an edge is as soft as the
// samples allow instead of a hard cut.
@fragment
fn fs_coverage(in: VsOut, @builtin(front_facing) front: bool) -> @location(0) vec4<f32> {
    return lit_pixel(in, front, true);
}

// Shadows of game shaders with `// @cut_shadows` (REN-15, decision 0596): the surface starts
// from the material's tinted base colour (not lit: the pass has no shadow maps to read), the
// game's `surface` function runs, and the texel casts only if it was kept and its alpha is not
// under the material's cutoff. Group 0 holds the light's view, as in every shadow pass.
@fragment
fn fs_shadow_cut(in: VsOut, @builtin(front_facing) front: bool) {
    let bits = u32(in.params.w + 0.5);
    var tint = in.base_color;
    if ((bits & PARAM_VERTEX_COLORS) != 0u) {
        tint = tint * in.color;
    }
    var base0 = tint;
    if (!GAME_OWN_MATERIAL) {
        var uv = in.uv;
        if ((u32(material.surface.y + 0.5) & SURFACE_UV) != 0u) {
            uv = surface_uv(in.uv, in.world_pos, in.normal);
        }
        base0 = tint * textureSample(base_tex, samp, uv);
    }
    var geo = normalize(in.normal);
    if (!front) {
        geo = -geo;
    }
    var s = Surface(base0, in.params.x, in.params.y, geo, vec3<f32>(0.0), 0.0);
    surface_hook(&s, SurfaceIn(in.world_pos, geo, in.uv, in.color, view.eye.xyz, view.eye.w, in.value));
    if (!GAME_OWN_MATERIAL && s.base_color.a < material.emissive.w) {
        discard;
    }
}

// Raises the GGX roughness by the normal's variance across the pixel footprint
// (Kaplanyan and Hoffman 2016, as Filament does it), capped so flat areas keep their look.
// `dn` holds the normal's change to the next pixel across and down.
fn specular_aa_roughness(roughness: f32, dn: mat2x3<f32>) -> f32 {
    let variance = lights.env.z * (dot(dn[0], dn[0]) + dot(dn[1], dn[1]));
    let kernel = min(2.0 * variance, 0.18);
    let a = roughness * roughness;
    return sqrt(sqrt(clamp(a * a + kernel, 0.0, 1.0)));
}

fn lit_pixel(in: VsOut, front: bool, coverage: bool) -> vec4<f32> {
    let bits = u32(in.params.w + 0.5);
    var tint = in.base_color;
    if ((bits & PARAM_VERTEX_COLORS) != 0u) {
        tint = tint * in.color;
    }
    // Branches on the material uniform: the same way for every pixel of a draw.
    let surface_bits = u32(material.surface.y + 0.5);
    var geo = normalize(in.normal);
    if (!front) {
        geo = -geo;
    }
    var ao = 1.0;
    var base0 = tint;
    var mr = vec4<f32>(1.0);
    var emissive0 = in.emissive.rgb;
    var n0 = geo;
    if (!GAME_OWN_MATERIAL) {
        var uv = in.uv;
        if ((surface_bits & SURFACE_UV) != 0u) {
            uv = surface_uv(in.uv, in.world_pos, in.normal);
        }
        if ((surface_bits & SURFACE_OCCLUSION) != 0u) {
            ao = mix(textureSample(occlusion_tex, samp, uv).r, 1.0, material.surface.z);
        }
        base0 = tint * textureSample(base_tex, samp, uv);
        mr = textureSample(mr_tex, samp, uv);
        emissive0 = in.emissive.rgb + material.emissive.rgb * textureSample(emissive_tex, samp, uv).rgb;
        let nm = textureSample(normal_tex, samp, uv).xyz;
        let slopes = normal_slopes(in.world_pos, uv);
        if ((bits & PARAM_NORMAL_MAP) != 0u) {
            n0 = perturb_normal(n0, slopes, nm, in.params.z);
        }
    }
    // Screen-space changes for edge quality (REN-2), taken here while every pixel of the
    // quad still runs (a game's surface function may discard): the alpha's change for
    // coverage, the normal's for specular anti-aliasing. Unused unless those are on.
    let alpha_width = fwidth(base0.a);
    let dn = mat2x3<f32>(dpdx(n0), dpdy(n0));
    let dp = mat2x3<f32>(dpdx(in.world_pos), dpdy(in.world_pos));
    var s = Surface(
        base0,
        clamp(in.params.x * mr.b, 0.0, 1.0),
        clamp(in.params.y * mr.g, 0.045, 1.0),
        n0,
        emissive0,
        select(0.0, 1.0, (surface_bits & SURFACE_UNLIT) != 0u),
    );
    surface_hook(&s, SurfaceIn(in.world_pos, geo, in.uv, in.color, view.eye.xyz, view.eye.w, in.value));
    // Decals (REN-7): the flag is the same for every pixel of a frame, the bit for a draw.
    if ((lights.count.z & FLAG_DECALS) != 0u && (bits & PARAM_NO_DECALS) == 0u) {
        apply_decals(&s, in.world_pos, geo, dp);
    }
    // Cut-out materials (decision 0280): nothing under the cutoff is drawn. With coverage
    // the alpha is sharpened to one pixel around the cutoff and becomes the sample mask.
    var base = s.base_color;
    if (coverage) {
        base.a = clamp((base.a - material.emissive.w) / max(alpha_width, 1e-4) + 0.5, 0.0, 1.0);
    } else if (!GAME_OWN_MATERIAL && base.a < material.emissive.w) {
        discard;
    }
    let metallic = clamp(s.metallic, 0.0, 1.0);
    var roughness = clamp(s.roughness, 0.045, 1.0);
    if ((lights.count.z & FLAG_SPECULAR_AA) != 0u) {
        roughness = specular_aa_roughness(roughness, dn);
    }
    let n = s.normal;
    // Debug views (decision 0420): one value of the surface instead of its lighting. Off (0)
    // in every frame but those `observe_screenshot` draws with `view`.
    let debug = (lights.count.z >> DEBUG_SHIFT) & 15u;
    if (debug != 0u) {
        return vec4<f32>(debug_color(debug, base.rgb, metallic, roughness, n, in.world_pos, bits), 1.0);
    }
    if (s.unlit > 0.5) {
        return finish(base.rgb + s.emissive, in.world_pos - view.eye.xyz, GAME_FOG * length(view.eye.xyz - in.world_pos), base.a);
    }

    let v = normalize(view.eye.xyz - in.world_pos);
    let n_dot_v = max(dot(n, v), 1e-4);
    let f0 = mix(vec3<f32>(0.04), base.rgb, metallic);
    let a = roughness * roughness;
    let a2 = a * a;

    let flags = lights.count.z;
    // Geometric normal facing the viewer's side, for ray origins and shadow lookups: seen from
    // behind, a double-sided surface would else look its shadow up inside itself.
    var ng = normalize(in.normal);
    if (!front) {
        ng = -ng;
    }
    // Reflections of other objects, premultiplied (rgb) with their total weight (a); the
    // environment or ambient reflection fills the rest. A probe (decision 0092), then on top
    // a ray-traced reflection (decision 0093): mirror-sharp, fading out toward the roughness
    // limit.
    var refl = vec4<f32>(0.0);
    if ((flags & FLAG_PROBES) != 0u) {
        let pr = probe_reflection(in.world_pos, reflect(-v, n), roughness);
        refl = vec4<f32>(pr.rgb * pr.a, pr.a);
    }
    if ((flags & FLAG_RT_REFLECT) != 0u && roughness < lights.rt.x) {
        let traced = rt_reflect(in.world_pos, ng, reflect(-v, n), roughness);
        let a = traced.a * (1.0 - smoothstep(0.5 * lights.rt.x, lights.rt.x, roughness));
        refl = vec4<f32>(refl.rgb * (1.0 - a) + traced.rgb * a, refl.a * (1.0 - a) + a);
    }
    var color = vec3<f32>(0.0);
    for (var i = 0u; i < lights.count.x; i = i + 1u) {
        let l = -normalize(lights.direction[i].xyz);
        let h = normalize(v + l);
        let n_dot_l = max(dot(n, l), 0.0);
        if (n_dot_l <= 0.0) {
            continue;
        }
        let n_dot_h = max(dot(n, h), 0.0);
        let v_dot_h = max(dot(v, h), 0.0);
        let d_den = n_dot_h * n_dot_h * (a2 - 1.0) + 1.0;
        let d = a2 / (PI * d_den * d_den);
        let vis = 0.5 / (n_dot_l * sqrt(n_dot_v * n_dot_v * (1.0 - a2) + a2)
                       + n_dot_v * sqrt(n_dot_l * n_dot_l * (1.0 - a2) + a2));
        let f = f0 + (1.0 - f0) * pow(1.0 - v_dot_h, 5.0);
        let diffuse = (1.0 - f) * (1.0 - metallic) * base.rgb / PI;
        // Scaled by PI so illuminance 1.0 lights a white diffuse surface to 1.0.
        var lit = (diffuse + d * vis * f) * lights.radiance[i].rgb * n_dot_l * PI;
        if (i == 0u && (flags & FLAG_SHADOWS) != 0u) {
            lit = lit * shadow_factor(in.world_pos, ng, l);
        }
        if (i == 0u && (flags & FLAG_CLOUDS) != 0u) {
            lit = lit * cloud_shade(in.world_pos, l);
        }
        if ((flags & FLAG_RT_SHADOWS) != 0u) {
            lit = lit * rt_sun(in.world_pos, ng, l, in.clip.xy);
        }
        color += lit;
    }
    // Point and spot lights: inverse-square falloff, windowed to zero at the range. Up to 16
    // from the uniform arrays, more from this pixel's clustered list (decision 0380).
    for (var j = 0u; j < min(lights.count.y, MAX_LOCAL); j = j + 1u) {
        let to_light = lights.local_pos[j].xyz - in.world_pos;
        let dist2 = max(dot(to_light, to_light), 1e-4);
        let l = to_light * inverseSqrt(dist2);
        var atten = local_attenuation(j, in.world_pos, ng, l, dist2);
        if (atten > 0.0 && (flags & FLAG_RT_SHADOWS) != 0u) {
            // Mask 1: models holding a shadow-casting lamp do not block lamps (decision 0065).
            atten = atten * rt_visible(in.world_pos, ng, l, sqrt(dist2), 1u);
        }
        if (atten > 0.0) {
            color += shade(n, v, l, base.rgb, f0, metallic, a2) * lights.local_rad[j].rgb * atten;
        }
    }
    if ((flags & FLAG_CLUSTERS) != 0u) {
        let list = cluster_list(in.world_pos);
        for (var k = 0u; k < list.y; k = k + 1u) {
            color += local_light_lit(cluster_light(list, k), in.world_pos, ng, n, v, base.rgb, f0, metallic, a2);
        }
    }
    // Ambient: diffuse part plus a rough stand-in for reflected sky (no environment map yet).
    var ambient_light = lights.ambient.rgb;
    if ((flags & FLAG_SKY) != 0u) {
        ambient_light = mix(lights.ground.rgb, lights.ambient.rgb, n.y * 0.5 + 0.5);
    }
    // Ambient occlusion (decision 0401) darkens sky, ambient and environment light only; the
    // screen's (REN-4, decision 0386) multiplies the material's.
    var env_strength = lights.env.x;
    if ((flags & FLAG_AO) != 0u) {
        ao = ao * screen_occlusion(in.world_pos);
    }
    if ((surface_bits & SURFACE_OCCLUSION) != 0u || (flags & FLAG_AO) != 0u) {
        ambient_light = ambient_light * ao;
        env_strength = env_strength * ao;
    }
    if ((flags & FLAG_LIGHT_GRID) != 0u) {
        let g = grid_light(in.world_pos, n);
        if (g.a > 0.0) {
            // Baked grid (REN-11): its light replaces the flat ambient or the environment's
            // irradiance, and dims the sky's reflection where the grid is darker than the sky.
            var occl = 1.0;
            if ((surface_bits & SURFACE_OCCLUSION) != 0u || (flags & FLAG_AO) != 0u) {
                occl = ao;
            }
            let baked = g.rgb * occl;
            if ((flags & FLAG_ENV) != 0u) {
                let sky_d = env_strength * sh_irradiance(n);
                let luma = vec3<f32>(0.2126, 0.7152, 0.0722);
                let dim = mix(1.0, clamp(dot(baked, luma) / max(dot(sky_d, luma), 1e-4), 0.0, 1.0), g.a);
                let spec = textureSampleLevel(env_tex, env_samp, env_uv(reflect(-v, n)), roughness * lights.env.y).rgb;
                color += mix(sky_d, baked, g.a) * base.rgb * (1.0 - metallic)
                    + (env_strength * dim * spec * (1.0 - refl.a) + refl.rgb) * env_brdf(f0, roughness, n_dot_v);
            } else {
                let amb = mix(ambient_light, baked, g.a);
                color += amb * base.rgb * (1.0 - metallic)
                    + amb * f0 * (1.0 - 0.5 * roughness) * (1.0 - refl.a)
                    + refl.rgb * env_brdf(f0, roughness, n_dot_v);
            }
            color += s.emissive;
            return finish(color, in.world_pos - view.eye.xyz, GAME_FOG * length(view.eye.xyz - in.world_pos), base.a);
        }
    }
    if ((flags & FLAG_ENV) != 0u) {
        // Environment: diffuse from its irradiance, specular from the mip blurred to match
        // the roughness, weighted by the split-sum BRDF.
        let r = reflect(-v, n);
        let spec = textureSampleLevel(env_tex, env_samp, env_uv(r), roughness * lights.env.y).rgb;
        if (refl.a > 0.0) {
            color += env_strength * sh_irradiance(n) * base.rgb * (1.0 - metallic)
                + (env_strength * spec * (1.0 - refl.a) + refl.rgb) * env_brdf(f0, roughness, n_dot_v);
        } else {
            color += env_strength * (sh_irradiance(n) * base.rgb * (1.0 - metallic)
                + spec * env_brdf(f0, roughness, n_dot_v));
        }
    } else if (refl.a > 0.0) {
        color += ambient_light * base.rgb * (1.0 - metallic)
            + ambient_light * f0 * (1.0 - 0.5 * roughness) * (1.0 - refl.a)
            + refl.rgb * env_brdf(f0, roughness, n_dot_v);
    } else {
        color += ambient_light * (base.rgb * (1.0 - metallic) + f0 * (1.0 - 0.5 * roughness));
    }
    color += s.emissive;
    return finish(color, in.world_pos - view.eye.xyz, GAME_FOG * length(view.eye.xyz - in.world_pos), base.a);
}

// The screen's ambient occlusion at a surface point (REN-4, decision 0386): the four texels
// of the half-size image around it, each counted by its bilinear weight and only as far as
// its depth key matches the point's, so the occlusion of one surface never spills onto
// another at an edge. A point that matches none (a see-through surface, a crowd) is open.
fn screen_occlusion(world_pos: vec3<f32>) -> f32 {
    let h = view.view_proj * vec4<f32>(world_pos, 1.0);
    let uv = vec2<f32>(h.x / h.w * 0.5 + 0.5, 0.5 - h.y / h.w * 0.5);
    let dims = textureDimensions(ao_screen);
    let t = uv * vec2<f32>(dims) - 0.5;
    let base = floor(t);
    let f = t - base;
    let fwd = normalize(vec3<f32>(view.view_proj[0].z, view.view_proj[1].z, view.view_proj[2].z));
    let key = dot(world_pos - view.eye.xyz, fwd);
    let hi = vec2<i32>(dims) - vec2<i32>(1);
    var sum = 0.0;
    var weight = 0.0;
    for (var k = 0; k < 4; k = k + 1) {
        let o = vec2<i32>(k & 1, k >> 1u);
        let s = textureLoad(ao_screen, clamp(vec2<i32>(base) + o, vec2<i32>(0), hi), 0).rg;
        let wx = select(1.0 - f.x, f.x, o.x == 1);
        let wy = select(1.0 - f.y, f.y, o.y == 1);
        let w = wx * wy * max(1.0 - abs(s.y - key) / (0.1 * key + 0.02), 0.0);
        sum += s.x * w;
        weight += w;
    }
    if (weight < 1e-4) {
        return 1.0;
    }
    return sum / weight;
}

// Fog column above `base` up to relative height `h`, in meters of full-density fog per meter
// climbed: full density below `base`, thinning by e every `1 / k` meters above (decision 0397).
fn fog_column(h: f32, k: f32) -> f32 {
    if (h <= 0.0) {
        return h;
    }
    let kh = k * h;
    if (kh < 1e-2) {
        return h * (1.0 - 0.5 * kh); // (1 - exp(-kh)) / k loses its digits here in f32
    }
    return (1.0 - exp(-kh)) / k;
}

// Fog between the camera and a point `distance` meters away along `ray` (any length), and
// its color. Without FLAG_FOG_HEIGHT: exponential squared in distance, one color (the old
// look, bit for bit). With it: the distance counts only as much fog as the heights it passes through hold (the
// mean density along the ray, exactly), and the color turns toward `fog_sun` near the sun.
// Returns rgb = fog color, a = how much of the surface still shows (1: no fog).
fn fog_at(ray: vec3<f32>, distance: f32) -> vec4<f32> {
    var dist = distance * lights.fog.w;
    var color = lights.fog.rgb;
    if ((lights.count.z & FLAG_FOG_HEIGHT) != 0u) {
        let k = lights.fog_height.y;
        let h0 = view.eye.y - lights.fog_height.x;
        let len = length(ray);
        let dir = select(vec3<f32>(0.0), ray / len, len > 0.0);
        let dh = dir.y * distance;
        var mean: f32;
        if (abs(dh) < 1e-3) {
            mean = exp(-k * max(h0 + 0.5 * dh, 0.0));
        } else {
            mean = (fog_column(h0 + dh, k) - fog_column(h0, k)) / dh;
        }
        dist = dist * mean;
        if (lights.count.x > 0u) {
            let toward = max(dot(dir, -normalize(lights.direction[0].xyz)), 0.0);
            let t2 = toward * toward;
            let t4 = t2 * t2;
            color = mix(color, lights.fog_sun.rgb, t4 * t4);
        }
    }
    return vec4<f32>(color, exp(-dist * dist));
}

// Debug views (decision 0420), numbered as `DebugView::code` in debug_view.rs. Linear
// colours: the sRGB target encodes them, and nothing is tone mapped or fogged.
const DEBUG_SHIFT: u32 = 16u;
// `InstIn.params.w` holds the level of detail drawn above the flag bits, in the level of
// detail view only (decision 0420).
const PARAM_LOD_SHIFT: u32 = 3u;

fn debug_color(mode: u32, base: vec3<f32>, metallic: f32, roughness: f32, n: vec3<f32>, p: vec3<f32>, bits: u32) -> vec3<f32> {
    switch mode {
        case 1u: { return base; }
        case 2u: { return n * 0.5 + 0.5; }
        // Distance from the eye: 1 / (1 + d / 10), so white at the eye, half grey at 10 m.
        case 3u: { return vec3<f32>(1.0 / (1.0 + 0.1 * length(view.eye.xyz - p))); }
        case 4u: { return vec3<f32>(roughness, metallic, 0.0); }
        case 5u: { return debug_ramp(debug_light_count(p, n)); }
        case 6u: { return debug_cascade(p, n); }
        case 7u: { return debug_ramp((bits >> PARAM_LOD_SHIFT) & 7u); }
        // Overdraw: black here; its own pass adds a layer per fragment over it.
        case 8u: { return vec3<f32>(0.0); }
        // Wireframe: base colour dimmed under the lines its own pass draws.
        case 9u: { return base * 0.3; }
        default: { return vec3<f32>(1.0, 0.0, 1.0); }
    }
}

// 0 dark blue, 1 blue, 2 cyan, 3 green, 4 yellow-green, 5 yellow, 6 orange, 7 red, 8+ white.
fn debug_ramp(k: u32) -> vec3<f32> {
    var ramp = array<vec3<f32>, 9>(
        vec3<f32>(0.0, 0.0, 0.1),
        vec3<f32>(0.0, 0.0, 1.0),
        vec3<f32>(0.0, 1.0, 1.0),
        vec3<f32>(0.0, 1.0, 0.0),
        vec3<f32>(0.5, 1.0, 0.0),
        vec3<f32>(1.0, 1.0, 0.0),
        vec3<f32>(1.0, 0.4, 0.0),
        vec3<f32>(1.0, 0.0, 0.0),
        vec3<f32>(1.0, 1.0, 1.0),
    );
    return ramp[min(k, 8u)];
}

// Lights reaching `p`: every directional light, and each point or spot light whose range,
// cone and shadow let some of its light reach it.
fn debug_light_count(p: vec3<f32>, n: vec3<f32>) -> u32 {
    var count = lights.count.x;
    for (var j = 0u; j < min(lights.count.y, MAX_LOCAL); j = j + 1u) {
        let to_light = lights.local_pos[j].xyz - p;
        let dist2 = max(dot(to_light, to_light), 1e-4);
        if (local_attenuation(j, p, n, to_light * inverseSqrt(dist2), dist2) > 0.0) {
            count = count + 1u;
        }
    }
    if ((lights.count.z & FLAG_CLUSTERS) != 0u) {
        let list = cluster_list(p);
        for (var k = 0u; k < list.y; k = k + 1u) {
            let lt = cluster_light(list, k);
            let to_light = lt.pos_range.xyz - p;
            let dist2 = max(dot(to_light, to_light), 1e-4);
            if (cluster_attenuation(lt, p, n, to_light * inverseSqrt(dist2), dist2) > 0.0) {
                count = count + 1u;
            }
        }
    }
    return count;
}

// The sun shadow cascade `shadow_factor` reads at `p` (1 red, 2 green, 3 blue, 4 yellow;
// grey outside every map or without shadows), darkened where the sun is shadowed.
fn debug_cascade(p: vec3<f32>, n: vec3<f32>) -> vec3<f32> {
    if ((lights.count.z & FLAG_SHADOWS) == 0u || lights.count.x == 0u) {
        return vec3<f32>(0.5);
    }
    var colors = array<vec3<f32>, 4>(
        vec3<f32>(1.0, 0.2, 0.2),
        vec3<f32>(0.2, 1.0, 0.2),
        vec3<f32>(0.2, 0.4, 1.0),
        vec3<f32>(1.0, 1.0, 0.2),
    );
    let l = -normalize(lights.direction[0].xyz);
    let count = max(lights.count.w, 1u);
    let margin = select(0.0, lights.post.y * lights.post.z + lights.post.y, count > 1u);
    for (var c = 0u; c < count; c = c + 1u) {
        var m = lights.shadow_view_proj;
        if (c > 0u) {
            m = lights.cascade_mats[c - 1u];
        }
        let clip = m * vec4<f32>(p, 1.0);
        let ndc = clip.xyz / clip.w;
        let uv = vec2<f32>(ndc.x * 0.5 + 0.5, 0.5 - ndc.y * 0.5);
        if (uv.x < margin || uv.x > 1.0 - margin || uv.y < margin || uv.y > 1.0 - margin || ndc.z > 1.0 || ndc.z < 0.0) {
            continue;
        }
        return colors[min(c, 3u)] * (0.35 + 0.65 * shadow_factor(p, n, l));
    }
    return vec3<f32>(0.5);
}

// Debug view passes (decision 0420): a constant per fragment, over the views' own pictures.
// Overdraw adds 1/16 per layer (16 or more layers are white); wireframe lines are white.
@fragment
fn fs_debug_overdraw() -> @location(0) vec4<f32> {
    return vec4<f32>(0.0625, 0.0625, 0.0625, 1.0);
}

@fragment
fn fs_debug_wire() -> @location(0) vec4<f32> {
    return vec4<f32>(1.0, 1.0, 1.0, 1.0);
}

// Tone mapping and fog, or (for bloom) fog only, in linear light: `fog.rgb` then holds the
// fog color mapped back through the tone curve, so fully fogged pixels end up the same.
// The surface is `distance` meters from the camera along `ray` (distance 0: no fog).
fn finish(lit: vec3<f32>, ray: vec3<f32>, distance: f32, alpha: f32) -> vec4<f32> {
    let flags = lights.count.z;
    var color = lit;
    if ((flags & FLAG_HDR) != 0u) {
        if ((flags & FLAG_FOG) != 0u) {
            let f = fog_at(ray, distance);
            color = mix(f.rgb, color, f.a);
        }
        return vec4<f32>(max(color, vec3<f32>(0.0)), alpha);
    }
    if ((flags & FLAG_TONEMAP) != 0u) {
        color = tonemap(color * lights.post.x);
    }
    if ((flags & FLAG_FOG) != 0u) {
        let f = fog_at(ray, distance);
        color = mix(f.rgb, color, f.a);
    }
    return vec4<f32>(clamp(color, vec3<f32>(0.0), vec3<f32>(1.0)), alpha);
}

// Sky background (decision 0066): a full-screen triangle at the far plane, drawn after
// models so only uncovered pixels run it. Fog thickens toward and below the horizon.
struct SkyOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) ndc: vec2<f32>,
};

@vertex
fn vs_sky(@builtin(vertex_index) i: u32) -> SkyOut {
    var out: SkyOut;
    let p = vec2<f32>(f32((i << 1u) & 2u), f32(i & 2u)) * 2.0 - 1.0;
    out.clip = vec4<f32>(p, 1.0, 1.0);
    out.ndc = p;
    return out;
}

@fragment
fn fs_sky(in: SkyOut) -> @location(0) vec4<f32> {
    let near = view.inv_view_proj * vec4<f32>(in.ndc, 0.0, 1.0);
    let far = view.inv_view_proj * vec4<f32>(in.ndc, 1.0, 1.0);
    let d = normalize(far.xyz / far.w - near.xyz / near.w);
    let color = textureSampleLevel(env_tex, env_samp, env_uv(d), 0.0).rgb;
    // Fog: as if the sky were 3 / density meters away at the horizon, farther upward.
    let up = max(d.y, 0.0);
    return finish(color, d, 3.0 / max(lights.fog.w, 1e-4) / (1.0 + 8.0 * up), 1.0);
}
