// Shapes body copies (package ANI-13, decision 0831): one thread per copy blends the local
// poses it plays, applies its body's shape channels, multiplies down the skeleton and writes
// one palette entry per pose image slot (three matrix rows and its swell). The same math as
// `engine_assets::body::pose`, which the tests compare it with.

struct BakeInfo {
    // First job of this bake, jobs, body nodes, pose image slots.
    jobs: vec4<u32>,
    // Where each table starts in `bake` (in vec4s): nodes, slots, channels, local poses.
    at: vec4<u32>,
    // Where the legs start in `bake` (0: none), then unused.
    gait: vec4<u32>,
};
@group(0) @binding(0) var<uniform> info: BakeInfo;
// Per node 4 vec4s: [parent (u32::MAX none), 0, 0, 0], axis (bits of f32), channels 0-3 plus
// one, channels 4-7 plus one. Per slot 4: [node, 0, 0, 0] and the inverse bind's three rows.
// Per channel 3: [kind, min, max, neutral byte], [axis xyz, depth], unused. Per frame and node
// 3: rotation, translation and scale. Legs (decision 0838): [legs, hips, spine (u32::MAX none),
// pairs in front of the back one], [forward, 0], then per leg 3: [upper, lower, end node, pairs
// before the back one], [bits (1 half a stride later, 2 on the spine), ankle, rest scale, 0],
// [bend, 0].
@group(0) @binding(1) var<storage, read> bake: array<vec4<u32>>;
// Twelve u32 per body: the set bits, 32 channel bytes, the stance.
@group(0) @binding(2) var<storage, read> records: array<u32>;
// Per job 6 vec4s: frames (A before, after, B before, after), blends (A, B, B's weight, 0),
// [body, first palette entry, 1 when it walks, bob], and for a walk [cycle, stride, spin,
// froude], [duty, shift, lift, crouch], [slope along x, along z, arms, stance].
@group(0) @binding(3) var<storage, read> jobs: array<vec4<u32>>;
@group(0) @binding(4) var<storage, read_write> palette: array<vec4<f32>>;

const MAX_NODES: u32 = 64u;
const JOB: u32 = 6u;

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
    let j = (info.jobs.x + id.x) * JOB;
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

// ---- Legs that step (decision 0838): the same math as `engine_assets::body_walk`. ----

const PI: f32 = 3.14159265358979;
const UP: vec3<f32> = vec3<f32>(0.0, 1.0, 0.0);
const IDENTITY_Q: vec4<f32> = vec4<f32>(0.0, 0.0, 0.0, 1.0);

// Shaped local pose, and every node's model-space matrix and turn.
var<private> lq: array<vec4<f32>, MAX_NODES>;
var<private> lt: array<vec3<f32>, MAX_NODES>;
var<private> ls: array<vec3<f32>, MAX_NODES>;
var<private> gm: array<mat4x4<f32>, MAX_NODES>;
var<private> gq: array<vec4<f32>, MAX_NODES>;
var<private> nf: array<vec4<f32>, MAX_NODES>;
var<private> na: array<vec3<f32>, MAX_NODES>;

struct Leg {
    nodes: vec3<u32>,
    behind: u32,
    other: bool,
    on_spine: bool,
    ankle: f32,
    bend: vec3<f32>,
};

// What moves the body of one copy: the spine's turn about its joint, the hips' about theirs and
// their lift.
struct Lift {
    rise: vec4<f32>,
    spine_at: vec3<f32>,
    roll: vec4<f32>,
    hips_at: vec3<f32>,
    up: f32,
    beside: vec3<f32>,
};

fn unit(a: vec3<f32>, other: vec3<f32>) -> vec3<f32> {
    let l = length(a);
    if (l > 1e-6) {
        return a / l;
    }
    return other;
}

fn qconj(q: vec4<f32>) -> vec4<f32> {
    return vec4<f32>(-q.xyz, q.w);
}

fn qunit(q: vec4<f32>) -> vec4<f32> {
    let l = length(q);
    if (l > 0.0) {
        return q / l;
    }
    return IDENTITY_Q;
}

fn qrot(q: vec4<f32>, v: vec3<f32>) -> vec3<f32> {
    let t = cross(q.xyz, v) * 2.0;
    return v + t * q.w + cross(q.xyz, t);
}

// A vector across `u`.
fn across(u: vec3<f32>) -> vec3<f32> {
    let o = select(vec3<f32>(0.0, 1.0, 0.0), vec3<f32>(1.0, 0.0, 0.0), abs(u.x) < 0.9);
    return unit(cross(u, o), vec3<f32>(0.0, 0.0, 1.0));
}

// The shortest turn from unit vector `a` onto `b`.
fn arc(a: vec3<f32>, b: vec3<f32>) -> vec4<f32> {
    let d = dot(a, b);
    if (d < -0.99999) {
        return vec4<f32>(across(a), 0.0);
    }
    return qunit(vec4<f32>(cross(a, b), 1.0 + d));
}

fn ease(t: f32) -> f32 {
    let c = clamp(t, 0.0, 1.0);
    return c * c * (3.0 - 2.0 * c);
}

fn joint(n: u32) -> vec3<f32> {
    return gm[n][3].xyz;
}

fn parent_turn(n: u32) -> vec4<f32> {
    let p = bake[info.at.x + n * 4u].x;
    if (p < n) {
        return gq[p];
    }
    return IDENTITY_Q;
}

fn leg_at(k: u32) -> Leg {
    let i = info.gait.x + 2u + k * 3u;
    let a = bake[i];
    let b = bake[i + 1u];
    var l: Leg;
    l.nodes = a.xyz;
    l.behind = a.w;
    l.other = (b.x & 1u) != 0u;
    l.on_spine = (b.x & 2u) != 0u;
    l.ankle = bitcast<f32>(b.y) * length(gm[a.z][0].xyz) / bitcast<f32>(b.z);
    l.bend = fvec(i + 2u).xyz;
    return l;
}

fn raised(w: Lift, on_spine: bool, p: vec3<f32>) -> vec3<f32> {
    if (on_spine) {
        return w.spine_at + qrot(w.rise, p - w.spine_at);
    }
    return p;
}

// Where a point of the body is once the hips and spine have moved.
fn placed(w: Lift, on_spine: bool, p: vec3<f32>) -> vec3<f32> {
    return w.hips_at + qrot(w.roll, raised(w, on_spine, p) - w.hips_at) + UP * w.up + w.beside;
}

// Where a foot planted under `hip` is, seen from the body, `s` strides after its hip passed it.
fn swept(hip: vec3<f32>, forward: vec3<f32>, stride: f32, spin: f32, s: f32) -> vec3<f32> {
    let a = -spin * s;
    return qrot(axis_angle(UP, a), hip) + qrot(axis_angle(UP, 0.5 * a), forward) * (-stride * s);
}

// How the legs of a body that are not all whole share the stride
// (`engine_assets::body_walk::plan`): per leg its length as a share of the whole leg (0 gone),
// its contact as a share of a whole body's, where in the stride that begins, and 1 if it carries.
var<private> plan_legs: array<vec4<f32>, 8>;

struct Plan {
    any: bool,
    // A leg is missing: the others touch down evenly round the stride.
    spaced: bool,
    hop: bool,
    // Leg a hopping body stands on.
    on: u32,
};

fn plan_of(body: u32, legs: u32, carry_front: f32) -> Plan {
    var p: Plan;
    let w0 = records[body * 12u + 10u];
    let w1 = records[body * 12u + 11u];
    if ((w0 | w1) == 0u) {
        return p;
    }
    var total = 0u;
    var left = 0u;
    for (var i = 0u; i < legs; i = i + 1u) {
        let word = select(w0, w1, i >= 4u);
        let byte = (word >> (8u * (i % 4u))) & 255u;
        var size = 1.0;
        if (byte == 255u) {
            size = 0.0;
        } else if (byte != 0u) {
            size = f32(min(byte, 99u)) / 100.0;
        }
        let l = leg_at(i);
        let steps = l.behind == 0u || carry_front > 0.02;
        let carries = steps && size >= 0.6;
        total = total + u32(steps);
        p.any = p.any || (steps && byte != 0u);
        // As in a walk, whatever the gait, so their order never changes.
        let at = fract(select(0.0, 0.5, l.other) + 0.25 * f32(l.behind));
        plan_legs[i] = vec4<f32>(size, 1.0, at, select(0.0, 1.0, carries));
        if (carries) {
            left = left + 1u;
            p.on = i;
        }
    }
    if (!p.any) {
        return p;
    }
    p.spaced = left < total;
    p.hop = p.spaced && left == 1u;
    var duty: array<f32, 8>;
    var start: array<f32, 8>;
    for (var i = 0u; i < legs; i = i + 1u) {
        let own = plan_legs[i];
        var d = 1.0;
        // A limp: short on the peg, long on the leg beside it.
        if (own.w > 0.0 && own.x < 1.0) {
            d = 0.8;
        }
        let pair = leg_at(i).behind;
        var rank = 0u;
        var earliest = own.z;
        for (var k = 0u; k < legs; k = k + 1u) {
            let o = plan_legs[k];
            if (k == i || o.w == 0.0) {
                continue;
            }
            if (own.x == 1.0 && o.x < 1.0 && leg_at(k).behind == pair) {
                d = d * 1.15;
            }
            rank = rank + u32(o.z < own.z || (o.z == own.z && k < i));
            earliest = min(earliest, o.z);
        }
        if (p.spaced) {
            d = d * select(1.15, 0.85, p.hop);
        }
        duty[i] = d;
        start[i] = select(0.0, earliest + f32(rank) / f32(max(left, 1u)), p.spaced && own.w > 0.0);
    }
    for (var i = 0u; i < legs; i = i + 1u) {
        plan_legs[i].y = duty[i];
        plan_legs[i].z = start[i];
    }
    return p;
}

fn step_legs(j: u32) {
    let walk = bitcast<vec4<f32>>(jobs[j + 3u]);
    let gait = bitcast<vec4<f32>>(jobs[j + 4u]);
    let more = bitcast<vec4<f32>>(jobs[j + 5u]);
    let bob_size = bitcast<f32>(jobs[j + 2u].w);
    let cycle = walk.x;
    let stride = walk.y;
    let spin = walk.z;
    let froude = walk.w;
    let duty_all = gait.x;
    let crouch = gait.w;
    let arms = clamp(more.z, 0.0, 1.0);
    let stance = more.w;
    let head = bake[info.gait.x];
    let legs = min(head.x, 8u);
    let hips = head.y;
    let spine = head.z;
    let front = head.w;
    let fwd = fvec(info.gait.x + 1u).xyz;
    let side = unit(cross(fwd, UP), vec3<f32>(-1.0, 0.0, 0.0));
    let slope = vec3<f32>(more.x, 0.0, more.y);
    let climb = dot(slope, fwd);
    let tilt = dot(slope, side);
    let carry_front = clamp((0.8 - stance) / 0.3, 0.0, 1.0);
    let plan = plan_of(jobs[j + 2u].x, legs, carry_front);
    // With a plan each pair stands on its lowest leg that carries: length and ankle height.
    var back_low = vec2<f32>(1e9, 0.0);
    var front_low = vec2<f32>(1e9, 0.0);
    var left_at = vec2<f32>(0.0);

    // Means over the back and the front pair: length and ankle height, and the joint's place.
    var back_sum = vec3<f32>(0.0);
    var front_sum = vec3<f32>(0.0);
    var back_at = vec3<f32>(0.0);
    var front_at = vec3<f32>(0.0);
    for (var k = 0u; k < legs; k = k + 1u) {
        let l = leg_at(k);
        let a = joint(l.nodes.x);
        let b = joint(l.nodes.y);
        let sum = vec3<f32>(distance(a, b) + distance(b, joint(l.nodes.z)), l.ankle, 1.0);
        if (l.behind == 0u) {
            back_sum = back_sum + sum;
            back_at = back_at + a;
        }
        if (l.behind == front) {
            front_sum = front_sum + sum;
            front_at = front_at + a;
        }
        if (plan.any && plan_legs[k].w > 0.0) {
            left_at = left_at + vec2<f32>(dot(a, side), 1.0);
            let own = select(vec2<f32>(sum.x * plan_legs[k].x, 0.0), sum.xy, plan_legs[k].x == 1.0);
            if (l.behind == 0u && own.x + own.y < back_low.x + back_low.y) {
                back_low = own;
            }
            if (l.behind == front && own.x + own.y < front_low.x + front_low.y) {
                front_low = own;
            }
        }
    }
    let nb = max(back_sum.z, 1.0);
    let nfr = max(front_sum.z, 1.0);
    var holds_back = back_sum.xy / nb;
    var holds_front = front_sum.xy / nfr;
    if (plan.any) {
        if (back_low.x < 1e8) {
            holds_back = back_low;
        } else {
            holds_back = vec2<f32>(0.25 * holds_back.x, 0.0);
        }
        if (front_low.x < 1e8) {
            holds_front = front_low;
        } else if (front == 0u) {
            holds_front = holds_back;
        }
    }
    let leg_back = max(holds_back.x, 1e-3);
    let ankle_back = holds_back.y;
    let leg_front = max(holds_front.x, 1e-3);
    let ankle_front = holds_front.y;
    let mid = back_at / nb;
    var bend = stance / 0.8;
    if (stance > 0.8) {
        bend = (1.0 - stance) / 0.2;
    }
    let high = crouch * leg_back * (1.0 - 0.25 * bend) + ankle_back;

    // The spine turns the front of the body up with the stance.
    var w: Lift;
    w.rise = IDENTITY_Q;
    w.spine_at = vec3<f32>(0.0);
    let has_spine = spine < MAX_NODES;
    if (has_spine && front > 0u) {
        w.spine_at = joint(spine);
        let v = front_at / nfr - mid;
        let z = dot(v, fwd);
        let span = sqrt(v.y * v.y + z * z);
        if (span > 1e-4) {
            let low = asin(clamp((crouch * (leg_front - leg_back) + ankle_front - ankle_back) / span + climb, -1.0, 1.0));
            let reach = max(asin(clamp((0.9 * leg_front + ankle_front - high) / span + climb, -1.0, 1.0)), low);
            let now = atan2(v.y, z);
            var want = low + (reach - low) * (stance / 0.8);
            if (stance > 0.8) {
                want = reach + (max(80.0 * PI / 180.0, now) - reach) * ((stance - 0.8) / 0.2);
            }
            w.rise = axis_angle(side, want - now);
        }
    }

    // The hips lean into turns and go to their height over the ground.
    w.hips_at = joint(hips);
    var width = 1e-3;
    var far = 1e-3;
    for (var k = 0u; k < legs; k = k + 1u) {
        let l = leg_at(k);
        let p = raised(w, l.on_spine, joint(l.nodes.x));
        width = max(width, abs(dot(p, side)));
        far = max(far, length(p.xz));
    }
    let most = min(asin(min(0.03 * min(leg_back, leg_front) / width, 1.0)), 0.3);
    let turned = spin * far;
    let moved = max(stride * stride + turned * turned, 1e-8);
    let lean = atan(froude * leg_back * spin * stride / moved) * select(0.5, 0.25, plan.any);
    w.roll = axis_angle(fwd, -clamp(lean, -most, most));
    var bob = bob_size * leg_back * cos(4.0 * PI * cycle) * sqrt(min(froude, 1.0));
    if (plan.hop) {
        let on = plan_legs[plan.on];
        let half = 0.5 * min(duty_all * on.y, max(0.8, duty_all));
        bob = 0.05 * min(froude * 10.0, 1.0) * leg_back
            * (cos(2.0 * PI * half) - cos(2.0 * PI * (cycle + on.z - half)));
    } else if (plan.any && plan.spaced) {
        // Steps spaced evenly leave no moment at which every hip may rise.
        bob = 0.0;
    }
    // The body goes over the legs it has left.
    w.beside = vec3<f32>(0.0);
    if (plan.any && plan.spaced) {
        w.beside = side * (-select(0.4, 0.8, plan.hop) * left_at.x / max(left_at.y, 1.0));
    }
    let drop = min(abs(tilt) * width + 0.5 * abs(climb) * stride * duty_all, 0.3 * leg_back);
    w.up = high + bob + dot(slope, mid) - drop - mid.y;
    let flat_foot = arc(UP, unit(vec3<f32>(-more.x, 1.0, -more.y), UP));

    for (var k = 0u; k < legs; k = k + 1u) {
        let l = leg_at(k);
        let carry = select(carry_front, 1.0, l.behind == 0u);
        let hangs = carry <= 0.02;
        let keep = select(0.0, arms, front > 0u && l.behind == front);
        var own = vec4<f32>(1.0, 1.0, 0.0, 1.0);
        if (plan.any) {
            own = plan_legs[k];
        }
        // An arm of a length of its own still hangs; a stump or nothing goes with the body.
        if (keep >= 1.0 || (own.w == 0.0 && (!hangs || own.x == 0.0))) {
            continue;
        }
        var delta = w.roll;
        if (l.on_spine) {
            delta = qmul(w.roll, w.rise);
        }
        let a = l.nodes.x;
        let b = l.nodes.y;
        let c = l.nodes.z;
        let pa = placed(w, l.on_spine, joint(a));
        let pb = placed(w, l.on_spine, joint(b));
        var pc = placed(w, l.on_spine, joint(c));
        let l1 = distance(pa, pb);
        // A peg ends on the lower bone.
        let peg = own.x != 1.0 && !hangs;
        var sole = l.ankle;
        if (peg) {
            let low = distance(pb, pc);
            pc = mix(pb, pc, max(own.x * (l1 + low) - l1, 0.05 * (l1 + low)) / max(low, 1e-6));
            sole = 0.0;
        }
        let l2 = distance(pb, pc);
        let whole = l1 + l2;
        let offset = select(0.0, 0.5, l.other);
        var goal: vec3<f32>;
        if (hangs) {
            let swing = sin(2.0 * PI * (cycle + offset));
            goal = pa - UP * (0.9 * whole) + fwd * (0.15 * whole * swing * min(froude * 4.0, 1.0));
        } else {
            let duty = min(duty_all * own.y, max(0.8, duty_all)) * carry;
            let phase = fract(cycle + select(offset + gait.y * f32(l.behind), own.z, plan.spaced));
            let under = vec3<f32>(pa.x, 0.0, pa.z);
            let s = phase - 0.5 * duty;
            goal = swept(under, fwd, stride, spin, s);
            if (phase >= duty) {
                let t = (phase - duty) / max(1.0 - duty, 1e-3);
                goal = mix(goal, swept(under, fwd, stride, spin, s - 1.0), ease(t));
                goal.y = goal.y + gait.z * whole * sin(PI * t);
            }
            goal.y = goal.y + dot(slope, goal) + sole;
        }
        // Two-bone reach, bending to the leg's own side.
        let u = unit(goal - pa, -UP);
        let knee_side = unit(l.bend - u * dot(l.bend, u), across(u));
        let least = abs(l1 - l2) + 0.01 * whole;
        let d = clamp(distance(goal, pa), least, max(whole * 0.999, least));
        let x = clamp((l1 * l1 - l2 * l2 + d * d) / (2.0 * d), -l1, l1);
        let knee = pa + u * x + knee_side * sqrt(max(l1 * l1 - x * x, 0.0));
        let end = pa + u * d;
        let first = arc(unit(pb - pa, u), unit(knee - pa, u));
        let second = arc(unit(qrot(first, pc - pb), u), unit(end - knee, u));
        let bent = qmul(first, delta);
        let low = qmul(second, bent);
        var foot = delta;
        if (!hangs) {
            foot = qmul(flat_foot, delta);
        }
        let qa = qunit(qmul(qconj(qmul(delta, parent_turn(a))), qmul(bent, gq[a])));
        let qb = qunit(qmul(qconj(qmul(bent, parent_turn(b))), qmul(low, gq[b])));
        let qc = qunit(qmul(qconj(qmul(low, parent_turn(c))), qmul(foot, gq[c])));
        lq[a] = nlerp(qa, lq[a], keep);
        lq[b] = nlerp(qb, lq[b], keep);
        if (!peg) {
            lq[c] = nlerp(qc, lq[c], keep);
        }
    }
    if (has_spine) {
        lq[spine] = qunit(qmul(qconj(parent_turn(spine)), qmul(w.rise, gq[spine])));
    }
    let hq = parent_turn(hips);
    var hs = vec3<f32>(1.0);
    let hp = bake[info.at.x + hips * 4u].x;
    if (hp < hips) {
        hs = vec3<f32>(length(gm[hp][0].xyz), length(gm[hp][1].xyz), length(gm[hp][2].xyz));
    }
    lq[hips] = qunit(qmul(qconj(hq), qmul(w.roll, gq[hips])));
    lt[hips] = lt[hips] + qrot(qconj(hq), UP * w.up + w.beside) / max(hs, vec3<f32>(1e-6));
}

// [`shape`] for a bake with legs: poses the copy, steps its legs when it walks, then writes its
// palette. Apart from `shape`, so bakes without legs pay nothing for it.
@compute @workgroup_size(64)
fn walk(@builtin(global_invocation_id) id: vec3<u32>) {
    if (id.x >= info.jobs.y) {
        return;
    }
    let j = (info.jobs.x + id.x) * JOB;
    let frames = jobs[j];
    let k = bitcast<vec4<f32>>(jobs[j + 1u]);
    let body = jobs[j + 2u].x;
    let first = jobs[j + 2u].y;
    let walks = jobs[j + 2u].z != 0u;
    let nodes = min(info.jobs.z, MAX_NODES);
    for (var n = 0u; n < nodes; n = n + 1u) {
        let s = node_shape(body, n);
        nf[n] = s.f;
        na[n] = s.girth_axis;
        let l = local_pose(frames, k, n);
        lq[n] = qmul(l.q, s.turn);
        ls[n] = l.s * s.f.z;
        let parent = bake[info.at.x + n * 4u].x;
        if (parent < n) {
            var ps: Shape;
            ps.f = nf[parent];
            ps.girth_axis = na[parent];
            lt[n] = shaped_offset(l.t, fvec(info.at.x + parent * 4u + 1u).xyz, ps);
            gm[n] = gm[parent] * trs(lt[n], lq[n], ls[n]);
            gq[n] = qmul(gq[parent], lq[n]);
        } else {
            lt[n] = l.t;
            gm[n] = trs(lt[n], lq[n], ls[n]);
            gq[n] = lq[n];
        }
    }
    if (walks) {
        step_legs(j);
        for (var n = 0u; n < nodes; n = n + 1u) {
            let parent = bake[info.at.x + n * 4u].x;
            if (parent < n) {
                gm[n] = gm[parent] * trs(lt[n], lq[n], ls[n]);
            } else {
                gm[n] = trs(lt[n], lq[n], ls[n]);
            }
        }
    }
    for (var slot = 0u; slot < info.jobs.w; slot = slot + 1u) {
        let si = info.at.y + slot * 4u;
        let n = min(bake[si].x, nodes - 1u);
        var s: Shape;
        s.f = nf[n];
        s.girth_axis = na[n];
        let axis = fvec(info.at.x + n * 4u + 1u).xyz;
        let b0 = fvec(si + 1u);
        let b1 = fvec(si + 2u);
        let b2 = fvec(si + 3u);
        let bind = transpose(mat4x4<f32>(b0, b1, b2, vec4<f32>(0.0, 0.0, 0.0, 1.0)));
        let m = gm[n] * own_scale(axis, s) * bind;
        let e = (first + slot) * 4u;
        palette[e] = vec4<f32>(m[0][0], m[1][0], m[2][0], m[3][0]);
        palette[e + 1u] = vec4<f32>(m[0][1], m[1][1], m[2][1], m[3][1]);
        palette[e + 2u] = vec4<f32>(m[0][2], m[1][2], m[2][2], m[3][2]);
        palette[e + 3u] = vec4<f32>(s.f.w, 0.0, 0.0, 0.0);
    }
}
