// Shapes body copies (package ANI-13, decision 0831): one thread per copy blends the local
// poses it plays, applies its body's shape channels, multiplies down the skeleton and writes
// one palette entry per pose image slot (three matrix rows and its swell). The same math as
// `engine_assets::body::pose`, which the tests compare it with.

struct BakeInfo {
    // First job of this bake, jobs, body nodes, pose image slots.
    jobs: vec4<u32>,
    // Where each table starts in `bake` (in vec4s): nodes, slots, channels, local poses.
    at: vec4<u32>,
};
@group(0) @binding(0) var<uniform> info: BakeInfo;
// Per node 4 vec4s: [parent (u32::MAX none), 0, 0, 0], axis (bits of f32), channels 0-3 plus
// one, channels 4-7 plus one. Per slot 4: [node, 0, 0, 0] and the inverse bind's three rows.
// Per channel 3: [kind, min, max, neutral byte], [axis xyz, depth], unused. Per frame and node
// 3: rotation, translation and scale.
@group(0) @binding(1) var<storage, read> bake: array<vec4<u32>>;
// Twelve u32 per body: the set bits, 32 channel bytes, the stance.
@group(0) @binding(2) var<storage, read> records: array<u32>;
// Per job 3 vec4s: frames (A before, after, B before, after), blends (A, B, B's weight), and
// [body, first palette entry, 0, 0].
@group(0) @binding(3) var<storage, read> jobs: array<vec4<u32>>;
@group(0) @binding(4) var<storage, read_write> palette: array<vec4<f32>>;

const MAX_NODES: u32 = 64u;

fn fvec(i: u32) -> vec4<f32> {
    return bitcast<vec4<f32>>(bake[i]);
}

fn channel_byte(body: u32, c: u32) -> u32 {
    let word = records[body * 12u + 1u + c / 4u];
    return (word >> ((c % 4u) * 8u)) & 255u;
}

// The value of channel `c` for `body`, as `ShapeChannel::value`.
fn channel_value(body: u32, c: u32) -> f32 {
    let h = bake[info.at.z + c * 3u];
    let kind = h.x;
    let lo_v = bitcast<f32>(h.y);
    let hi_v = bitcast<f32>(h.z);
    let nb = h.w;
    let geometric = kind <= 2u;
    let neutral = select(0.0, 1.0, geometric);
    if ((records[body * 12u] & (1u << c)) == 0u) {
        return neutral;
    }
    let b = channel_byte(body, c);
    let n = clamp(neutral, lo_v, hi_v);
    var lo = lo_v;
    var hi = n;
    var k = 0.0;
    if (b <= nb) {
        if (nb != 0u) {
            k = f32(b) / f32(nb);
        }
    } else {
        lo = n;
        hi = hi_v;
        k = f32(b - nb) / f32(255u - nb);
    }
    if (geometric) {
        return lo * pow(hi / lo, k);
    }
    return lo + (hi - lo) * k;
}

fn qmul(a: vec4<f32>, b: vec4<f32>) -> vec4<f32> {
    return vec4<f32>(
        a.w * b.x + a.x * b.w + a.y * b.z - a.z * b.y,
        a.w * b.y - a.x * b.z + a.y * b.w + a.z * b.x,
        a.w * b.z + a.x * b.y - a.y * b.x + a.z * b.w,
        a.w * b.w - a.x * b.x - a.y * b.y - a.z * b.z,
    );
}

fn nlerp(a: vec4<f32>, b: vec4<f32>, k: f32) -> vec4<f32> {
    let s = select(1.0, -1.0, dot(a, b) < 0.0);
    let q = mix(a, s * b, k);
    let l = length(q);
    if (l > 0.0) {
        return q / l;
    }
    return vec4<f32>(0.0, 0.0, 0.0, 1.0);
}

fn trs(t: vec3<f32>, q: vec4<f32>, s: vec3<f32>) -> mat4x4<f32> {
    let x2 = q.x + q.x;
    let y2 = q.y + q.y;
    let z2 = q.z + q.z;
    let xx = q.x * x2;
    let xy = q.x * y2;
    let xz = q.x * z2;
    let yy = q.y * y2;
    let yz = q.y * z2;
    let zz = q.z * z2;
    let wx = q.w * x2;
    let wy = q.w * y2;
    let wz = q.w * z2;
    return mat4x4<f32>(
        vec4<f32>(1.0 - (yy + zz), xy + wz, xz - wy, 0.0) * s.x,
        vec4<f32>(xy - wz, 1.0 - (xx + zz), yz + wx, 0.0) * s.y,
        vec4<f32>(xz + wy, yz - wx, 1.0 - (xx + yy), 0.0) * s.z,
        vec4<f32>(t, 1.0),
    );
}

// Node `n`'s local pose row `r` (0 rotation, 1 translation, 2 scale) at frame `f`.
fn local_row(f: u32, n: u32, r: u32) -> vec4<f32> {
    return fvec(info.at.w + (f * info.jobs.z + n) * 3u + r);
}

struct Local {
    q: vec4<f32>,
    t: vec3<f32>,
    s: vec3<f32>,
};

fn local_pose(frames: vec4<u32>, k: vec4<f32>, n: u32) -> Local {
    var q = nlerp(local_row(frames.x, n, 0u), local_row(frames.y, n, 0u), k.x);
    var t = mix(local_row(frames.x, n, 1u), local_row(frames.y, n, 1u), k.x).xyz;
    var s = mix(local_row(frames.x, n, 2u), local_row(frames.y, n, 2u), k.x).xyz;
    if (k.z > 0.0) {
        let qb = nlerp(local_row(frames.z, n, 0u), local_row(frames.w, n, 0u), k.y);
        let tb = mix(local_row(frames.z, n, 1u), local_row(frames.w, n, 1u), k.y).xyz;
        let sb = mix(local_row(frames.z, n, 2u), local_row(frames.w, n, 2u), k.y).xyz;
        q = nlerp(q, qb, k.z);
        t = mix(t, tb, k.z);
        s = mix(s, sb, k.z);
    }
    var out: Local;
    out.q = q;
    out.t = t;
    out.s = s;
    return out;
}

struct Shape {
    // length, girth, size, swell
    f: vec4<f32>,
    girth_axis: vec3<f32>,
    turn: vec4<f32>,
};

fn axis_angle(axis: vec3<f32>, angle: f32) -> vec4<f32> {
    let l = length(axis);
    if (l <= 0.0) {
        return vec4<f32>(0.0, 0.0, 0.0, 1.0);
    }
    return vec4<f32>(axis / l * sin(0.5 * angle), cos(0.5 * angle));
}

fn node_shape(body: u32, n: u32) -> Shape {
    var s: Shape;
    s.f = vec4<f32>(1.0, 1.0, 1.0, 0.0);
    s.girth_axis = vec3<f32>(0.0);
    s.turn = vec4<f32>(0.0, 0.0, 0.0, 1.0);
    let base = info.at.x + n * 4u;
    for (var k = 0u; k < 8u; k = k + 1u) {
        let lane = bake[base + 2u + k / 4u][k % 4u];
        if (lane == 0u) {
            continue;
        }
        let c = lane - 1u;
        let v = channel_value(body, c);
        let kind = bake[info.at.z + c * 3u].x;
        let extra = fvec(info.at.z + c * 3u + 1u);
        if (kind == 0u) {
            s.f.x = s.f.x * v;
        } else if (kind == 1u) {
            s.f.y = s.f.y * v;
            if (any(extra.xyz != vec3<f32>(0.0))) {
                s.girth_axis = extra.xyz;
            }
        } else if (kind == 2u) {
            s.f.z = s.f.z * v;
        } else if (kind == 3u) {
            s.f.w = s.f.w + v * extra.w;
        } else {
            s.turn = qmul(s.turn, axis_angle(extra.xyz, radians(v)));
        }
    }
    return s;
}

// The child's offset under its parent's own length and girth (`shaped_offset`).
fn shaped_offset(t: vec3<f32>, axis: vec3<f32>, p: Shape) -> vec3<f32> {
    let along = dot(t, axis);
    let par = axis * along;
    var perp = t - par;
    if (all(p.girth_axis == vec3<f32>(0.0))) {
        perp = perp * p.f.y;
    } else {
        perp = perp + p.girth_axis * (dot(perp, p.girth_axis) * (p.f.y - 1.0));
    }
    return par * p.f.x + perp;
}

// A node's own scale (`own_scale`). Built column by column: a write to one dynamically
// indexed matrix element makes FXC (Direct3D) unroll the loop around it, and the shaping loop
// that calls this cannot be unrolled.
fn own_scale(axis: vec3<f32>, s: Shape) -> mat4x4<f32> {
    let g = s.girth_axis;
    let both = all(g == vec3<f32>(0.0));
    let c0 = scale_column(vec3<f32>(1.0, 0.0, 0.0), axis, axis.x, g, g.x, both, s);
    let c1 = scale_column(vec3<f32>(0.0, 1.0, 0.0), axis, axis.y, g, g.y, both, s);
    let c2 = scale_column(vec3<f32>(0.0, 0.0, 1.0), axis, axis.z, g, g.z, both, s);
    return mat4x4<f32>(
        vec4<f32>(c0, 0.0),
        vec4<f32>(c1, 0.0),
        vec4<f32>(c2, 0.0),
        vec4<f32>(0.0, 0.0, 0.0, 1.0),
    );
}

// Column `c` of [`own_scale`]: `id` its unit vector, `ac` and `gc` the axis's and the girth
// axis's component `c`. Each row is the same sum as before, in the same order.
fn scale_column(id: vec3<f32>, axis: vec3<f32>, ac: f32, g: vec3<f32>, gc: f32, both: bool, s: Shape) -> vec3<f32> {
    let aa = axis * ac;
    var across = (s.f.y - 1.0) * g * gc;
    if (both) {
        across = (s.f.y - 1.0) * (id - aa);
    }
    return id + (s.f.x - 1.0) * aa + across;
}

@compute @workgroup_size(64)
fn shape(@builtin(global_invocation_id) id: vec3<u32>) {
    if (id.x >= info.jobs.y) {
        return;
    }
    let j = (info.jobs.x + id.x) * 3u;
    let frames = jobs[j];
    let k = bitcast<vec4<f32>>(jobs[j + 1u]);
    let body = jobs[j + 2u].x;
    let first = jobs[j + 2u].y;
    let nodes = min(info.jobs.z, MAX_NODES);
    var global: array<mat4x4<f32>, MAX_NODES>;
    // Each node's length, girth and girth axis, which its children's offsets need.
    var shapes: array<vec4<f32>, MAX_NODES>;
    var gaxes: array<vec3<f32>, MAX_NODES>;
    for (var n = 0u; n < nodes; n = n + 1u) {
        let s = node_shape(body, n);
        shapes[n] = s.f;
        gaxes[n] = s.girth_axis;
        let l = local_pose(frames, k, n);
        let q = qmul(l.q, s.turn);
        let parent = bake[info.at.x + n * 4u].x;
        if (parent < n) {
            var ps: Shape;
            ps.f = shapes[parent];
            ps.girth_axis = gaxes[parent];
            let paxis = fvec(info.at.x + parent * 4u + 1u).xyz;
            let t = shaped_offset(l.t, paxis, ps);
            global[n] = global[parent] * trs(t, q, l.s * s.f.z);
        } else {
            global[n] = trs(l.t, q, l.s * s.f.z);
        }
    }
    for (var slot = 0u; slot < info.jobs.w; slot = slot + 1u) {
        let si = info.at.y + slot * 4u;
        let n = min(bake[si].x, nodes - 1u);
        var s: Shape;
        s.f = shapes[n];
        s.girth_axis = gaxes[n];
        let axis = fvec(info.at.x + n * 4u + 1u).xyz;
        let b0 = fvec(si + 1u);
        let b1 = fvec(si + 2u);
        let b2 = fvec(si + 3u);
        let bind = transpose(mat4x4<f32>(b0, b1, b2, vec4<f32>(0.0, 0.0, 0.0, 1.0)));
        let m = global[n] * own_scale(axis, s) * bind;
        let e = (first + slot) * 4u;
        palette[e] = vec4<f32>(m[0][0], m[1][0], m[2][0], m[3][0]);
        palette[e + 1u] = vec4<f32>(m[0][1], m[1][1], m[2][1], m[3][1]);
        palette[e + 2u] = vec4<f32>(m[0][2], m[1][2], m[2][2], m[3][2]);
        palette[e + 3u] = vec4<f32>(s.f.w, 0.0, 0.0, 0.0);
    }
}
