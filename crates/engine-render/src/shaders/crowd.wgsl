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
    // Multiplies the part's base colour.
    @location(7) tint: vec4<f32>,
};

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
    // The copy's transform: yaw about +Y, uniform scale, then position.
    let sn = sin(c.motion.x);
    let cs = cos(c.motion.x);
    var out: CrowdPoint;
    let turned = vec3<f32>(cs * local.x + sn * local.z, local.y, cs * local.z - sn * local.x);
    out.world = turned * c.place.w + c.place.xyz;
    // Yaw only for normals (the fragment stage normalizes).
    out.normal = vec3<f32>(cs * ln.x + sn * ln.z, ln.y, cs * ln.z - sn * ln.x);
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
    out.value = vec4<f32>(0.0);
    return out;
}

// Depth-only pass from the shadow-casting light (group 0 holds the light's view-projection).
@vertex
fn vs_crowd_shadow(in: VsIn, c: CrowdIn, s: CrowdSkin) -> @builtin(position) vec4<f32> {
    let p = crowd_point(in, c, s);
    return view.view_proj * vec4<f32>(p.world, 1.0);
}
