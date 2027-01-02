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
    // x = the part's first slot (its skin's first joint, or its rigid node), y = the part's
    // index (look bits name parts by it)
    slot: vec4<u32>,
};
@group(3) @binding(1) var<uniform> crowd_part: CrowdPartU;

// A crowd's looks (decision 0824): a strip of patch images side by side, and what the look
// values mean. A crowd without `CrowdLooks` binds a white texel and zeros.
@group(3) @binding(2) var crowd_patches: texture_2d<f32>;
struct CrowdLooksU {
    // x = patch images in the strip, y = the parts the second colour takes (bit per part),
    // z = places, w unused.
    info: vec4<u32>,
    // Each place on the model's texture: corner u, v and size, as texture coordinates.
    places: array<vec4<f32>, 16>,
};
@group(3) @binding(3) var<uniform> crowd_looks: CrowdLooksU;

// Shaped copies' palette (decision 0831): four vec4 per entry, the slot's skin matrix rows and
// its swell. A mesh copy whose look lane 3 is not 0 reads entries from `look.w - 1` on, written
// this frame by the shaping pass (body.wgsl); other copies never read it.
@group(3) @binding(4) var<storage, read> body_palette: array<vec4<f32>>;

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
    // The look block (decision 0824): x the second colour (8-bit rgb, strength in the top
    // byte), y the fade (bits 0-7), patch (8-15, 0 none), place (16-23) and shine of its edges (24-31), z the parts
    // hidden, w on meshes a shaped copy's first palette entry plus one (decision 0832; 0: not
    // shaped), on cards the body index.
    @location(15) look: vec4<u32>,
};

// True when the copy's look hides this part.
fn crowd_hidden(c: CrowdIn) -> bool {
    let part = crowd_part.slot.y;
    return part < 32u && (c.look.z & (1u << part)) != 0u;
}

// The part's base colour under the copy's second colour, where its crowd's looks give it this
// part.
fn crowd_second(base: vec4<f32>, c: CrowdIn) -> vec4<f32> {
    let part = crowd_part.slot.y;
    if (part >= 32u || (crowd_looks.info.y & (1u << part)) == 0u) {
        return base;
    }
    let s = unpack4x8unorm(c.look.x);
    return vec4<f32>(base.rgb * mix(vec3<f32>(1.0), s.rgb, s.a), base.a);
}

// Lays the copy's patch over the surface (the crowd shader's surface hook): patch k of the
// strip at place p, both carried in `value.xy`; its alpha says how much covers.
fn crowd_patch(s: ptr<function, Surface>, i: SurfaceIn) {
    let k = u32(i.value.x + 0.5);
    let p = u32(i.value.y + 0.5);
    let n = crowd_looks.info.x;
    if (k == 0u || k > n || p >= crowd_looks.info.z) {
        return;
    }
    let r = crowd_looks.places[p];
    let q = (i.uv - r.xy) / r.zw;
    if (any(q < vec2<f32>(0.0)) || any(q > vec2<f32>(1.0))) {
        return;
    }
    let uv = vec2<f32>((f32(k - 1u) + q.x) / f32(n), q.y);
    let t = textureSampleLevel(crowd_patches, samp, uv, 0.0);
    (*s).base_color = vec4<f32>(mix((*s).base_color.rgb, t.rgb, t.a), (*s).base_color.a);
}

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

// Row r of the joint matrix of slot offset `j`, blended between frames and clips; a shaped
// copy's own palette row.
fn crowd_row(c: CrowdIn, j: u32, r: u32) -> vec4<f32> {
    if (c.look.w != 0u) {
        return body_palette[(c.look.w - 1u + crowd_part.slot.x + j) * 4u + r];
    }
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

// A shaped copy's swell at a vertex: its joints' swells by weight.
fn crowd_swell(c: CrowdIn, s: CrowdSkin) -> f32 {
    let base = c.look.w - 1u + crowd_part.slot.x;
    return body_palette[(base + s.joints.x) * 4u + 3u].x * s.weights.x
        + body_palette[(base + s.joints.y) * 4u + 3u].x * s.weights.y
        + body_palette[(base + s.joints.z) * 4u + 3u].x * s.weights.z
        + body_palette[(base + s.joints.w) * 4u + 3u].x * s.weights.w;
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
    var local = vec4<f32>(dot(s0, p), dot(s1, p), dot(s2, p), 1.0);
    var ln = vec3<f32>(dot(s0.xyz, in.normal), dot(s1.xyz, in.normal), dot(s2.xyz, in.normal));
    if (c.look.w != 0u) {
        // A shaped copy's matrices may scale unevenly: normals take the cofactor (the inverse
        // transpose up to a positive factor), and the swell pushes along the normal.
        ln = vec3<f32>(
            dot(cross(s1.xyz, s2.xyz), in.normal),
            dot(cross(s2.xyz, s0.xyz), in.normal),
            dot(cross(s0.xyz, s1.xyz), in.normal),
        );
        let swell = crowd_swell(c, s);
        if (swell != 0.0) {
            local = vec4<f32>(local.xyz + normalize(ln) * swell, 1.0);
        }
    }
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
    return crowd_vertex(in, c, s);
}

// Part instances of bodies drawn as parts (decision 0848): each is the index of its copy in
// the frame's crowd instances, read here from storage, so the CPU writes 4 bytes per part
// instead of the whole copy. Only the parts pipelines' group 3 has this binding.
@group(3) @binding(5) var<storage, read> crowd_copies: array<u32>;

struct PartIn {
    @location(3) copy: u32,
};

// Words of one crowd instance (`CrowdInstance`, 76 bytes).
const COPY_WORDS: u32 = 19u;

// Copy `k` of the frame's crowd instances, decoded as the vertex stage reads its attributes:
// tint as 8-bit unorm, up as 16-bit snorm.
fn crowd_copy(k: u32) -> CrowdIn {
    let b = k * COPY_WORDS;
    var c: CrowdIn;
    c.place = bitcast<vec4<f32>>(vec4<u32>(crowd_copies[b], crowd_copies[b + 1u], crowd_copies[b + 2u], crowd_copies[b + 3u]));
    c.motion = bitcast<vec4<f32>>(vec4<u32>(crowd_copies[b + 4u], crowd_copies[b + 5u], crowd_copies[b + 6u], crowd_copies[b + 7u]));
    c.frames = vec4<u32>(crowd_copies[b + 8u], crowd_copies[b + 9u], crowd_copies[b + 10u], crowd_copies[b + 11u]);
    c.tint = unpack4x8unorm(crowd_copies[b + 12u]);
    c.up = vec4<f32>(unpack2x16snorm(crowd_copies[b + 13u]), unpack2x16snorm(crowd_copies[b + 14u]));
    c.look = vec4<u32>(crowd_copies[b + 15u], crowd_copies[b + 16u], crowd_copies[b + 17u], crowd_copies[b + 18u]);
    return c;
}

@vertex
fn vs_part(in: VsIn, p: PartIn, s: CrowdSkin) -> VsOut {
    return crowd_vertex(in, crowd_copy(p.copy), s);
}

@vertex
fn vs_part_shadow(in: VsIn, p: PartIn, s: CrowdSkin) -> @builtin(position) vec4<f32> {
    let w = crowd_point(in, crowd_copy(p.copy), s);
    return view.view_proj * vec4<f32>(w.world, 1.0);
}

fn crowd_vertex(in: VsIn, c: CrowdIn, s: CrowdSkin) -> VsOut {
    let p = crowd_point(in, c, s);
    var out: VsOut;
    out.clip = view.view_proj * vec4<f32>(p.world, 1.0);
    // A hidden part's triangles all land outside the view, so none is drawn.
    if (crowd_hidden(c)) {
        out.clip = vec4<f32>(2.0, 2.0, 2.0, 1.0);
    }
    out.world_pos = p.world;
    out.normal = p.normal;
    out.uv = in.uv;
    out.base_color = crowd_second(crowd_part.base_color, c) * vec4<f32>(c.tint.rgb, 1.0);
    out.params = crowd_part.params;
    // w: how much a held part is marked (decision 0840); no light is given off here.
    out.emissive = vec4<f32>(0.0, 0.0, 0.0, f32(c.look.y >> 24u) / 255.0);
    out.color = in.color;
    // x, y: patch and place; z: the fade; w: how much is left beside its card.
    let fade = f32(c.look.y & 255u) / 255.0;
    out.value = vec4<f32>(f32((c.look.y >> 8u) & 255u), f32((c.look.y >> 16u) & 255u), fade, c.tint.a);
    return out;
}

// A pixel's place in a fixed screen pattern, 0 to 1 (interleaved gradient noise). A copy
// fading out keeps the pixels under its share and its image card the rest, so the two together
// cover every pixel once. The same function is in crowd_card.wgsl.
fn crowd_dither(px: vec2<f32>) -> f32 {
    return fract(52.9829189 * fract(dot(floor(px), vec2<f32>(0.06711056, 0.00583715))));
}

// The lit crowd pixel; a copy cross-fading into its card (decision 0469) drops the pixels its
// card draws, and a fading copy (decision 0824) all but its share of the shown ones. Lighting
// runs first so the discard leaves every derivative defined.
@fragment
fn fs_crowd(in: VsOut, @builtin(front_facing) front: bool) -> @location(0) vec4<f32> {
    var color = lit_pixel(in, front, false);
    if (in.emissive.w > 0.0) {
        // A marked part shines at its edges, and a little all over.
        let facing = abs(dot(normalize(in.normal), normalize(view.eye.xyz - in.world_pos)));
        let edge = 1.0 - clamp(facing, 0.0, 1.0);
        color = vec4<f32>(color.rgb + in.emissive.w * (0.06 + 0.9 * edge * edge * edge), color.a);
    }
    // The share kept: with no fade (z = 1) exactly today's test.
    let kept = in.value.w * in.value.z;
    if (kept < 1.0 && crowd_dither(in.clip.xy) >= kept) {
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
    // The part drawn here, plus one (0: empty), so a card's second colour finds its parts.
    @location(2) part: u32,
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
    out.part = min(crowd_part.slot.y + 1u, 255u);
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
