// Crowds from a baked pose image (decision 0466). Appended to pbr.wgsl (same view, lights,
// material and fragment shader); only the vertex stage differs. Each instance is one copy:
// its place, yaw, tint, the pose image slots of the frames it shows and how to blend them.
// Every mesh part draws the same instances; what differs per part (its material and its
// first slot) is a uniform at a dynamic offset. The CPU skins nothing: the joint matrices are
// read and blended here.

// Three vec4 rows (a 3x4 matrix) per pose image slot; row r of slot s is at s * 3 + r.
@group(3) @binding(0) var<storage, read> crowd_poses: array<vec4<f32>>;

struct CrowdPartU {
    base_color: vec4<f32>,
    // metallic, roughness, normal_scale, bits (as `InstIn.params`)
    params: vec4<f32>,
    // x = the part's first slot (its skin's first joint, or its rigid node)
    slot: vec4<u32>,
};
@group(3) @binding(1) var<uniform> crowd_part: CrowdPartU;

struct CrowdIn {
    // Position x, y, z and uniform scale.
    @location(3) place: vec4<f32>,
    // x = yaw in radians, y = from A's frame before to after, z = the same for B, w = weight
    // of B (0: B unread).
    @location(4) motion: vec4<f32>,
    // First pose image slot of: clip A at the frame before, clip A at the frame after, clip B
    // before, clip B after. The part's own first slot is added here.
    @location(9) frames: vec4<u32>,
    // Multiplies the part's base colour; alpha is how much of a mid copy is left as it
    // cross-fades into its image card (1: all of it, decision 0469).
    @location(7) tint: vec4<f32>,
    // The way the copy stands (decision 0763): xyz a unit vector, +Y on flat ground.
    @location(14) up: vec4<f32>,
};

// The turn that stands a copy on `up` (as `engine_core::spatial::up_frame`): the columns are
// where the model's +X, +Y and +Z go. The shortest turn from +Y, so +Y gives the identity and
// flat crowds draw exactly as before; straight down it is a half turn about +X.
fn crowd_frame(up: vec3<f32>) -> mat3x3<f32> {
    let u = normalize(up);
    if (1.0 + u.y < 1e-6) {
        return mat3x3<f32>(vec3<f32>(1.0, 0.0, 0.0), vec3<f32>(0.0, -1.0, 0.0), vec3<f32>(0.0, 0.0, -1.0));
    }
    let k = 1.0 / (1.0 + u.y);
    return mat3x3<f32>(
        vec3<f32>(1.0 - k * u.x * u.x, -u.x, -k * u.x * u.z),
        u,
        vec3<f32>(-k * u.x * u.z, -u.z, 1.0 - k * u.z * u.z),
    );
}

struct CrowdSkin {
    @location(10) joints: vec4<u32>,
    @location(11) weights: vec4<f32>,
};

// Row r of the joint matrix of slot offset `j`, blended between frames and clips.
fn crowd_row(c: CrowdIn, j: u32, r: u32) -> vec4<f32> {
    let f = c.frames + vec4<u32>(crowd_part.slot.x + j);
    let a = mix(crowd_poses[f.x * 3u + r], crowd_poses[f.y * 3u + r], c.motion.y);
    if (c.motion.w <= 0.0) {
        return a;
    }
    let b = mix(crowd_poses[f.z * 3u + r], crowd_poses[f.w * 3u + r], c.motion.z);
    return mix(a, b, c.motion.w);
}

// One row of the skin matrix: the four joints' rows by weight.
fn crowd_skin_row(c: CrowdIn, s: CrowdSkin, r: u32) -> vec4<f32> {
    var m = crowd_row(c, s.joints.x, r) * s.weights.x;
    if (s.weights.y != 0.0) {
        m = m + crowd_row(c, s.joints.y, r) * s.weights.y;
    }
    if (s.weights.z != 0.0) {
        m = m + crowd_row(c, s.joints.z, r) * s.weights.z;
    }
    if (s.weights.w != 0.0) {
        m = m + crowd_row(c, s.joints.w, r) * s.weights.w;
    }
    return m;
}

struct CrowdPoint {
    world: vec3<f32>,
    normal: vec3<f32>,
};

fn crowd_point(in: VsIn, c: CrowdIn, s: CrowdSkin) -> CrowdPoint {
    let s0 = crowd_skin_row(c, s, 0u);
    let s1 = crowd_skin_row(c, s, 1u);
    let s2 = crowd_skin_row(c, s, 2u);
    let p = vec4<f32>(in.position, 1.0);
    let local = vec4<f32>(dot(s0, p), dot(s1, p), dot(s2, p), 1.0);
    let ln = vec3<f32>(dot(s0.xyz, in.normal), dot(s1.xyz, in.normal), dot(s2.xyz, in.normal));
    // The copy's transform: yaw about its up, stood on that up, uniform scale, then position.
    let sn = sin(c.motion.x);
    let cs = cos(c.motion.x);
    let frame = crowd_frame(c.up.xyz);
    var out: CrowdPoint;
    let turned = vec3<f32>(cs * local.x + sn * local.z, local.y, cs * local.z - sn * local.x);
    out.world = frame * turned * c.place.w + c.place.xyz;
    // Turns only for normals (the fragment stage normalizes).
    out.normal = frame * vec3<f32>(cs * ln.x + sn * ln.z, ln.y, cs * ln.z - sn * ln.x);
    return out;
}

@vertex
fn vs_crowd(in: VsIn, c: CrowdIn, s: CrowdSkin) -> VsOut {
    let p = crowd_point(in, c, s);
    var out: VsOut;
    out.clip = view.view_proj * vec4<f32>(p.world, 1.0);
    out.world_pos = p.world;
    out.normal = p.normal;
    out.uv = in.uv;
    out.base_color = crowd_part.base_color * vec4<f32>(c.tint.rgb, 1.0);
    out.params = crowd_part.params;
    out.emissive = vec4<f32>(0.0);
    out.color = in.color;
    out.value = vec4<f32>(0.0, 0.0, 0.0, c.tint.a);
    return out;
}

// A pixel's place in a fixed screen pattern, 0 to 1 (interleaved gradient noise). A copy
// fading out keeps the pixels under its share and its image card the rest, so the two together
// cover every pixel once. The same function is in crowd_card.wgsl.
fn crowd_dither(px: vec2<f32>) -> f32 {
    return fract(52.9829189 * fract(dot(floor(px), vec2<f32>(0.06711056, 0.00583715))));
}

// The lit crowd pixel; a copy cross-fading into its card (decision 0469) drops the pixels its
// card draws. Lighting runs first so the discard leaves every derivative defined.
@fragment
fn fs_crowd(in: VsOut, @builtin(front_facing) front: bool) -> @location(0) vec4<f32> {
    let color = lit_pixel(in, front, false);
    if (in.value.w < 1.0 && crowd_dither(in.clip.xy) >= in.value.w) {
        discard;
    }
    return color;
}

// ---- The card atlas (decision 0469) ----
//
// Drawn once per bake: every instance is one cell, the copy at the origin turned so the
// orthographic camera (`view.view_proj`, looking down -Z) sees it from one direction, at one
// frame. `frames.zw` is the cell's top-left pixel, added to the projection so one draw per part
// fills every cell; `view.viewport` holds the atlas size.
@vertex
fn vs_crowd_atlas(in: VsIn, c: CrowdIn, s: CrowdSkin) -> VsOut {
    let p = crowd_point(in, c, s);
    var out: VsOut;
    var clip = view.view_proj * vec4<f32>(p.world, 1.0);
    clip.x = clip.x + 2.0 * f32(c.frames.z) * view.viewport.z;
    clip.y = clip.y - 2.0 * f32(c.frames.w) * view.viewport.w;
    out.clip = clip;
    out.world_pos = p.world;
    out.normal = p.normal;
    out.uv = in.uv;
    out.base_color = crowd_part.base_color;
    out.params = crowd_part.params;
    out.emissive = vec4<f32>(0.0);
    out.color = in.color;
    out.value = vec4<f32>(0.0);
    return out;
}

struct CrowdAtlasOut {
    // Base colour (an sRGB image) and coverage.
    @location(0) color: vec4<f32>,
    // Normal x and y seen from the cell's camera (z faces it), depth toward the camera (0.5 at
    // the copy's axis), surface: 0.5 when metallic plus 0.49 times roughness.
    @location(1) data: vec4<f32>,
};

@fragment
fn fs_crowd_atlas(in: VsOut, @builtin(front_facing) front: bool) -> CrowdAtlasOut {
    let bits = u32(in.params.w + 0.5);
    var tint = in.base_color;
    if ((bits & PARAM_VERTEX_COLORS) != 0u) {
        tint = tint * in.color;
    }
    var uv = in.uv;
    if ((u32(material.surface.y + 0.5) & SURFACE_UV) != 0u) {
        uv = transform_uv(in.uv);
    }
    let base = tint * textureSample(base_tex, samp, uv);
    let mr = textureSample(mr_tex, samp, uv);
    let nm = textureSample(normal_tex, samp, uv).xyz;
    var n = normalize(in.normal);
    if (!front) {
        n = -n;
    }
    let slopes = normal_slopes(in.world_pos, uv);
    if ((bits & PARAM_NORMAL_MAP) != 0u) {
        n = perturb_normal(n, slopes, nm, in.params.z);
    }
    let metallic = clamp(in.params.x * mr.b, 0.0, 1.0);
    let roughness = clamp(in.params.y * mr.g, 0.045, 1.0);
    var out: CrowdAtlasOut;
    out.color = vec4<f32>(base.rgb, 1.0);
    out.data = vec4<f32>(
        n.xy * 0.5 + 0.5,
        1.0 - in.clip.z,
        select(0.0, 0.5, metallic >= 0.5) + 0.49 * roughness,
    );
    if (base.a < material.emissive.w) {
        discard;
    }
    return out;
}

// Depth-only pass from the shadow-casting light (group 0 holds the light's view-projection).
@vertex
fn vs_crowd_shadow(in: VsIn, c: CrowdIn, s: CrowdSkin) -> @builtin(position) vec4<f32> {
    let p = crowd_point(in, c, s);
    return view.view_proj * vec4<f32>(p.world, 1.0);
}
