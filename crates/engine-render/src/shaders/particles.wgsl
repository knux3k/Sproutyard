// Particles (decision 0282): camera-facing quads computed entirely from game time. Nothing
// is simulated or stored: particle `first + i` of an emitter started `i / rate` seconds before
// the newest one, and its random start (point, direction) comes from hashing its number, so
// any tick draws the same picture on any GPU and the CPU never touches a particle.

struct ViewU {
    view_proj: mat4x4<f32>,
    eye: vec4<f32>,
    inv_view_proj: mat4x4<f32>,
    cluster: vec4<f32>, // light grid (decision 0380); same layout as pbr.wgsl
    // Target size in pixels: width, height, 1 / width, 1 / height (decision 0711).
    viewport: vec4<f32>,
};

struct EmitterU {
    model: mat4x4<f32>,
    inverse: mat4x4<f32>,
    start_color: vec4<f32>,
    end_color: vec4<f32>,
    // rate (per second), lifetime (s), speed (m/s), cos(spread)
    a: vec4<f32>,
    // gravity (m/s^2), start size, end size, start radius (m)
    b: vec4<f32>,
    // age of particle `first` or of the burst (s), exposure (0: no tone mapping), drag, noise (m)
    c: vec4<f32>,
    // seed, first particle number, flags | shape << 8, trail segments
    d: vec4<u32>,
    // shape size xyz, noise frequency
    shape: vec4<f32>,
    // size range min, max, density share, stretch seconds
    look: vec4<f32>,
    // trail seconds, trail end width, frames per second
    trail: vec4<f32>,
    // light multiplier rgb, soft distance in meters (0: hard, REN-13)
    light: vec4<f32>,
    // frame columns, rows, colour keys, size keys
    counts: vec4<u32>,
    // world direction gravity pulls against (unit)
    up: vec4<f32>,
    // burst start offset in the entity's axes
    offset: vec4<f32>,
    colors: array<vec4<f32>, 8>,
    color_at: array<vec4<f32>, 2>,
    sizes: array<vec4<f32>, 2>,
    size_at: array<vec4<f32>, 2>,
    // Height fog (decision 0397), as pbr.wgsl draws it: fog rgb (display colors, or linear
    // into the bloom target) and density; base height, falloff, 1 when on, 1 for alpha blend;
    // fog color toward the sun; direction toward the sun, w = 1 when there is one.
    fog: vec4<f32>,
    fog_height: vec4<f32>,
    fog_sun: vec4<f32>,
    sun: vec4<f32>,
};

// Bits of `e.d.z` (the same as in particles.rs).
const FLAG_BURST: u32 = 1u;
const FLAG_WRAP: u32 = 2u;
const FLAG_STRETCH: u32 = 4u;
const FLAG_TRAIL: u32 = 8u;
const FLAG_RANDOM_FRAME: u32 = 16u;

@group(0) @binding(0) var<uniform> view: ViewU;
@group(1) @binding(0) var<uniform> e: EmitterU;
@group(2) @binding(0) var tex: texture_2d<f32>;
@group(2) @binding(1) var samp: sampler;
// Soft particles only (REN-13): the view's depth copy of the opaque models, one sample.
@group(3) @binding(0) var scene_depth: texture_depth_2d;

struct VsOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) uv: vec2<f32>,
    @location(1) color: vec4<f32>,
    // rgb = fog color, a = how much of the particle still shows (decision 0397).
    @location(2) fog: vec4<f32>,
};

fn pcg(v: u32) -> u32 {
    let s = v * 747796405u + 2891336453u;
    let w = ((s >> ((s >> 28u) + 4u)) ^ s) * 277803737u;
    return (w >> 22u) ^ w;
}

fn rand(h: ptr<function, u32>) -> f32 {
    *h = pcg(*h);
    return f32(*h >> 8u) / 16777216.0;
}

// What one particle drew at birth. The first five random numbers are drawn in the order of
// decision 0282, so an emitter without optional parts keeps its exact pattern.
struct Born {
    start: vec3<f32>,
    dir: vec3<f32>,
    // noise phases (xyz) and a second octave's phase (w)
    phase: vec4<f32>,
    scale: f32,
    frame: f32,
};

fn unit_dir(h: ptr<function, u32>) -> vec3<f32> {
    let z = 2.0 * rand(h) - 1.0;
    let phi = 6.2831853 * rand(h);
    let r = sqrt(max(0.0, 1.0 - z * z));
    return vec3<f32>(r * cos(phi), z, r * sin(phi));
}

fn born(n: u32) -> Born {
    var b: Born;
    var h = pcg(n ^ pcg(e.d.x));
    // Direction within the cone around +Y, uniform over the cap.
    let cos_t = mix(1.0, e.a.w, rand(&h));
    let sin_t = sqrt(max(0.0, 1.0 - cos_t * cos_t));
    let phi = 6.2831853 * rand(&h);
    b.dir = vec3<f32>(sin_t * cos(phi), cos_t, sin_t * sin(phi));
    let shape = e.d.z >> 8u;
    if (shape <= 1u) {
        // Start point uniform in the ball.
        let radius = select(e.b.w, e.shape.x, shape == 1u);
        let z = 2.0 * rand(&h) - 1.0;
        let phi2 = 6.2831853 * rand(&h);
        let rz = sqrt(max(0.0, 1.0 - z * z));
        b.start = vec3<f32>(rz * cos(phi2), z, rz * sin(phi2)) * radius * pow(rand(&h), 1.0 / 3.0);
    } else if (shape == 2u) {
        // On the sphere, the cone turned onto the outward normal.
        let nrm = unit_dir(&h);
        b.start = nrm * e.shape.x;
        var t = cross(vec3<f32>(0.0, 1.0, 0.0), nrm);
        if (dot(t, t) < 1e-8) {
            t = vec3<f32>(1.0, 0.0, 0.0);
        }
        t = normalize(t);
        let bt = cross(nrm, t);
        b.dir = t * b.dir.x + nrm * b.dir.y + bt * b.dir.z;
    } else if (shape == 3u) {
        b.start = (vec3<f32>(rand(&h), rand(&h), rand(&h)) * 2.0 - 1.0) * e.shape.xyz;
    } else {
        let ang = 6.2831853 * rand(&h);
        let r = e.shape.x + (rand(&h) - 0.5) * e.shape.y;
        b.start = vec3<f32>(cos(ang) * r, 0.0, sin(ang) * r);
    }
    b.phase = vec4<f32>(rand(&h), rand(&h), rand(&h), rand(&h)) * 6.2831853;
    b.scale = mix(e.look.x, e.look.y, rand(&h));
    b.frame = rand(&h);
    return b;
}

// Distance factor of the start speed and the fall under gravity after `age` seconds, with
// linear drag `k` (closed forms of v' = -k v and v' = -k v - g).
fn travel(age: f32) -> vec2<f32> {
    let k = e.c.z;
    if (k <= 0.0) {
        return vec2<f32>(age, 0.5 * e.b.x * age * age);
    }
    let s = (1.0 - exp(-k * age)) / k;
    return vec2<f32>(s, e.b.x * (age - s) / k);
}

// The slow wander, zero at birth: two sines per axis at the noise frequency.
fn wander(b: Born, age: f32) -> vec3<f32> {
    if (e.c.w <= 0.0) {
        return vec3<f32>(0.0);
    }
    let w = 6.2831853 * e.shape.w;
    let p = b.phase.xyz;
    let q = p.yzx + b.phase.w;
    let now = sin(w * age + p) + 0.5 * sin(2.3 * w * age + q);
    let then = sin(p) + 0.5 * sin(q);
    return (now - then) * e.c.w;
}

// World position of particle `b` at `age`, before any wrapping.
fn place(b: Born, age: f32) -> vec3<f32> {
    let t = travel(age);
    let local = b.start + e.offset.xyz + b.dir * (e.a.z * t.x);
    let world = (e.model * vec4<f32>(local, 1.0)).xyz;
    return world - e.up.xyz * t.y + wander(b, age);
}

// The world shift that wraps a point at `world` into the box (zero without wrapping). The
// point is first taken back by the box's own position (`world - 2t` in the entity's axes is
// `world - t` measured from the box), so the field stays still in the world while the box
// moves, then wrapped round the box's faces. One shift moves a whole trail, so a ribbon never spans the box.
fn wrap_shift(world: vec3<f32>) -> vec3<f32> {
    if ((e.d.z & FLAG_WRAP) == 0u) {
        return vec3<f32>(0.0);
    }
    let half = max(e.shape.xyz, vec3<f32>(1e-4));
    let u = (e.inverse * vec4<f32>(world, 1.0)).xyz + (e.inverse * vec4<f32>(0.0, 0.0, 0.0, 1.0)).xyz;
    let wrapped = u - 2.0 * half * floor((u + half) / (2.0 * half));
    return (e.model * vec4<f32>(wrapped, 1.0)).xyz - world;
}

// How far into the box's faces a wrapped particle is: 1 inside, 0 on a face.
fn wrap_fade(world: vec3<f32>) -> f32 {
    if ((e.d.z & FLAG_WRAP) == 0u) {
        return 1.0;
    }
    let half = max(e.shape.xyz, vec3<f32>(1e-4));
    let u = abs((e.inverse * vec4<f32>(world, 1.0)).xyz) / half;
    let f = clamp((1.0 - u) / 0.1, vec3<f32>(0.0), vec3<f32>(1.0));
    return f.x * f.y * f.z;
}

fn key(v: array<vec4<f32>, 2>, i: u32) -> f32 {
    return v[i / 4u][i % 4u];
}

fn color_at(k: f32) -> vec4<f32> {
    let n = e.counts.z;
    if (n == 0u) {
        return mix(e.start_color, e.end_color, k);
    }
    var c = e.colors[0];
    for (var i = 1u; i < n; i = i + 1u) {
        let a = key(e.color_at, i - 1u);
        let b = key(e.color_at, i);
        if (k >= a) {
            c = mix(e.colors[i - 1u], e.colors[i], clamp((k - a) / max(b - a, 1e-6), 0.0, 1.0));
        }
    }
    return c;
}

fn size_at(k: f32) -> f32 {
    let n = e.counts.w;
    if (n == 0u) {
        return mix(e.b.y, e.b.z, k);
    }
    var s = key(e.sizes, 0u);
    for (var i = 1u; i < n; i = i + 1u) {
        let a = key(e.size_at, i - 1u);
        let b = key(e.size_at, i);
        if (k >= a) {
            s = mix(key(e.sizes, i - 1u), key(e.sizes, i), clamp((k - a) / max(b - a, 1e-6), 0.0, 1.0));
        }
    }
    return s;
}

// The cell of a sprite sheet for this particle at `age`.
fn frame_uv(uv: vec2<f32>, b: Born, age: f32, k: f32) -> vec2<f32> {
    let cols = e.counts.x;
    let rows = e.counts.y;
    if (cols * rows <= 1u) {
        return uv;
    }
    let total = f32(cols * rows);
    var f = select(k * total, age * e.trail.z, e.trail.z > 0.0);
    if ((e.d.z & FLAG_RANDOM_FRAME) != 0u) {
        f = f + floor(b.frame * total);
    }
    let i = u32(floor(f)) % (cols * rows);
    let cell = vec2<f32>(f32(i % cols), f32(i / cols));
    return (cell + uv) / vec2<f32>(f32(cols), f32(rows));
}

const HIDDEN: vec4<f32> = vec4<f32>(0.0, 0.0, 2.0, 1.0);

@vertex
fn vs_main(@builtin(vertex_index) vi: u32, @builtin(instance_index) ii: u32) -> VsOut {
    var out: VsOut;
    let life = e.a.y;
    let burst = (e.d.z & FLAG_BURST) != 0u;
    let age = select(e.c.x - f32(ii) / e.a.x, e.c.x, burst);
    if (age < 0.0 || age >= life) {
        // Not born yet or already gone: outside the clip volume.
        out.clip = HIDDEN;
        return out;
    }
    let n = e.d.y + ii;
    if (e.look.z < 1.0) {
        // Thinned (decision 0404): kept or skipped by its number alone, so a change of share
        // never moves a particle that stays.
        let keep = f32(pcg(n ^ 0x68E31DA4u ^ pcg(e.d.x ^ 0x1B56C4E9u)) >> 8u) / 16777216.0;
        if (keep >= e.look.z) {
            out.clip = HIDDEN;
            return out;
        }
    }
    let b = born(n);
    var corners = array<vec2<f32>, 6>(
        vec2<f32>(-1.0, -1.0), vec2<f32>(1.0, -1.0), vec2<f32>(1.0, 1.0),
        vec2<f32>(-1.0, -1.0), vec2<f32>(1.0, 1.0), vec2<f32>(-1.0, 1.0),
    );
    let c = corners[vi % 6u];

    if ((e.d.z & FLAG_TRAIL) != 0u) {
        // A ribbon through the particle's own past positions: segment `seg` runs from
        // `seg / segments` to `(seg + 1) / segments` of the trail's length behind it.
        let segs = f32(max(e.d.w, 1u));
        let shift = wrap_shift(place(b, age));
        let seg = f32(vi / 6u);
        let along = (seg + c.y * 0.5 + 0.5) / segs;
        let a_here = max(age - e.trail.x * along, 0.0);
        let p = place(b, a_here) + shift;
        let step = e.trail.x / segs;
        let axis = place(b, min(a_here + step * 0.5, age)) - place(b, max(a_here - step * 0.5, 0.0));
        let to_eye = normalize(view.eye.xyz - p);
        var side = cross(axis, to_eye);
        if (dot(side, side) < 1e-12) {
            side = cross(vec3<f32>(0.0, 1.0, 0.0), to_eye);
        }
        side = normalize(side);
        let k = a_here / life;
        let width = size_at(age / life) * b.scale * mix(1.0, e.trail.y, along);
        out.clip = view.view_proj * vec4<f32>(p + side * (c.x * 0.5 * width), 1.0);
        out.uv = frame_uv(vec2<f32>(c.x * 0.5 + 0.5, along), b, age, age / life);
        var col = color_at(k);
        col.a = col.a * (1.0 - along) * wrap_fade(p);
        out.color = vec4<f32>(col.rgb * e.light.rgb, col.a);
        out.fog = particle_fog(p);
        return out;
    }

    let free = place(b, age);
    let world = free + wrap_shift(free);
    let k = age / life;
    let size = size_at(k) * b.scale;
    let to_eye = normalize(view.eye.xyz - world);
    var right = cross(vec3<f32>(0.0, 1.0, 0.0), to_eye);
    if (dot(right, right) < 1e-8) {
        right = vec3<f32>(1.0, 0.0, 0.0);
    }
    right = normalize(right);
    var up = cross(to_eye, right);
    var half_len = 0.5 * size;
    if ((e.d.z & FLAG_STRETCH) != 0u) {
        // Along the motion seen from the eye, as long as the size plus the way covered in
        // `look.w` seconds.
        let h = min(age, 1.0 / 120.0);
        var moved = vec3<f32>(0.0);
        if (h > 0.0) {
            moved = (free - place(b, age - h)) / h;
        }
        let across = moved - to_eye * dot(moved, to_eye);
        let len = length(across);
        if (len > 1e-5) {
            up = across / len;
            right = cross(up, to_eye);
            half_len = 0.5 * (size + len * e.look.w);
        }
    }
    let p = world + right * (c.x * 0.5 * size) + up * (c.y * half_len);
    out.clip = view.view_proj * vec4<f32>(p, 1.0);
    out.uv = frame_uv(vec2<f32>(c.x * 0.5 + 0.5, 0.5 - c.y * 0.5), b, age, k);
    var col = color_at(k);
    col.a = col.a * wrap_fade(world);
    out.color = vec4<f32>(col.rgb * e.light.rgb, col.a);
    out.fog = particle_fog(p);
    return out;
}

// Fog column up to relative height `h` (same as pbr.wgsl, decision 0397).
fn fog_column(h: f32, k: f32) -> f32 {
    if (h <= 0.0) {
        return h;
    }
    let kh = k * h;
    if (kh < 1e-2) {
        return h * (1.0 - 0.5 * kh);
    }
    return (1.0 - exp(-kh)) / k;
}

// Fog between the eye and world point `p`, per vertex: particles are small, so the fog
// across one is even. Same formula as `fog_at` in pbr.wgsl. Off: no fog.
fn particle_fog(p: vec3<f32>) -> vec4<f32> {
    if (e.fog_height.z == 0.0) {
        return vec4<f32>(0.0, 0.0, 0.0, 1.0);
    }
    let ray = p - view.eye.xyz;
    let distance = length(ray);
    let dir = select(vec3<f32>(0.0), ray / distance, distance > 0.0);
    let k = e.fog_height.y;
    let h0 = view.eye.y - e.fog_height.x;
    let dh = ray.y;
    var mean: f32;
    if (abs(dh) < 1e-3) {
        mean = exp(-k * max(h0 + 0.5 * dh, 0.0));
    } else {
        mean = (fog_column(h0 + dh, k) - fog_column(h0, k)) / dh;
    }
    let dist = distance * e.fog.w * mean;
    var color = e.fog.rgb;
    if (e.sun.w > 0.0) {
        let t2 = max(dot(dir, e.sun.xyz), 0.0);
        let t4 = t2 * t2 * t2 * t2;
        color = mix(color, e.fog_sun.rgb, t4 * t4);
    }
    return vec4<f32>(color, exp(-dist * dist));
}

// Fog over a premultiplied color: an alpha-blended particle turns toward the fog color, an
// additive one fades (the fog behind it is already drawn).
fn apply_fog(rgb: vec3<f32>, alpha: f32, fog: vec4<f32>) -> vec3<f32> {
    if (e.fog_height.z == 0.0) {
        return rgb;
    }
    if (e.fog_height.w > 0.0) {
        return mix(fog.rgb * alpha, rgb, fog.a);
    }
    return rgb * fog.a;
}

fn tonemap(c: vec3<f32>) -> vec3<f32> {
    let x = max(c, vec3<f32>(0.0));
    return clamp((x * (2.51 * x + 0.03)) / (x * (2.43 * x + 0.59) + 0.14), vec3<f32>(0.0), vec3<f32>(1.0));
}

// Premultiplied: additive pipelines add rgb, alpha pipelines also cover by alpha. `fade`
// scales the coverage (1 for hard particles).
fn shade_final(in: VsOut, fade: f32) -> vec4<f32> {
    var t = textureSample(tex, samp, in.uv) * in.color;
    t.a = t.a * fade;
    var rgb = t.rgb * t.a;
    if (e.c.y > 0.0) {
        rgb = tonemap(rgb * e.c.y);
    }
    return vec4<f32>(apply_fog(rgb, t.a, in.fog), t.a);
}

// Into the floating-point target of bloom: linear light, tone mapped later.
fn shade_hdr(in: VsOut, fade: f32) -> vec4<f32> {
    var t = textureSample(tex, samp, in.uv) * in.color;
    t.a = t.a * fade;
    return vec4<f32>(apply_fog(max(t.rgb, vec3<f32>(0.0)) * t.a, t.a, in.fog), t.a);
}

// Distance from the eye to the depth `d` at window position `xy` of a view image of `size`.
fn eye_distance(xy: vec2<f32>, d: f32, size: vec2<f32>) -> f32 {
    let ndc = vec2<f32>(xy.x / size.x * 2.0 - 1.0, 1.0 - xy.y / size.y * 2.0);
    let p = view.inv_view_proj * vec4<f32>(ndc, d, 1.0);
    return distance(p.xyz / p.w, view.eye.xyz);
}

// Soft particles (REN-13): 0 where the particle meets the surface behind it, rising to 1
// at `e.light.w` meters in front of it, measured along the eye ray. Nothing drawn behind
// (sky) leaves it whole.
fn soft_fade(clip: vec4<f32>) -> f32 {
    let size = vec2<f32>(textureDimensions(scene_depth));
    let px = clamp(vec2<i32>(clip.xy), vec2<i32>(0), vec2<i32>(size) - 1);
    let d = textureLoad(scene_depth, px, 0);
    if (d >= 1.0) {
        return 1.0;
    }
    let gap = eye_distance(clip.xy, d, size) - eye_distance(clip.xy, clip.z, size);
    return clamp(gap / e.light.w, 0.0, 1.0);
}

@fragment
fn fs_main(in: VsOut) -> @location(0) vec4<f32> {
    return shade_final(in, 1.0);
}

@fragment
fn fs_hdr(in: VsOut) -> @location(0) vec4<f32> {
    return shade_hdr(in, 1.0);
}

@fragment
fn fs_main_soft(in: VsOut) -> @location(0) vec4<f32> {
    return shade_final(in, soft_fade(in.clip));
}

@fragment
fn fs_hdr_soft(in: VsOut) -> @location(0) vec4<f32> {
    return shade_hdr(in, soft_fade(in.clip));
}
