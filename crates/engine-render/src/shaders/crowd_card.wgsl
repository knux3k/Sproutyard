// Far crowd copies as image cards (decisions 0469 and 0763). Appended to pbr.wgsl (same view,
// lights and lighting); group 2 is the plain material (white textures), group 3 the bake's
// card atlas. A card is two triangles at the copy, facing the camera and leaning back with it
// about the copy's own up (+Y on flat ground, the way out on a round world), with its feet on
// the ground. It shows the atlas cell of the elevation and direction nearest the camera's,
// seen from the copy, at the two atlas frames around the copy's clip time, blended. The cell's
// normal and depth rebuild the surface point, so the card is lit like the mesh it stands for.

@group(3) @binding(0) var card_color: texture_2d<f32>;
@group(3) @binding(1) var card_data: texture_2d<f32>;
@group(3) @binding(2) var card_samp: sampler;
// The high sheet (decision 0763): the views from above, cells as large as the level ones.
@group(3) @binding(4) var card_high_color: texture_2d<f32>;
@group(3) @binding(5) var card_high_data: texture_2d<f32>;
// Which part each texel shows, plus one (decision 0825): one byte a texel, the level sheet's
// rows then the high sheet's (`CardU::parts` says where).
@group(3) @binding(6) var<storage, read> card_parts: array<u32>;

struct CardU {
    // Half width, bottom and top of the card in model units; directions round the copy.
    shape: vec4<f32>,
    // The level sheet: cells across one row; one cell's width and height as a share of the
    // sheet; elevations.
    grid: vec4<f32>,
    // The high sheet the same way; unused.
    high: vec4<f32>,
    // The elevations in radians, lowest first (unused ones repeat the last).
    tilts: vec4<f32>,
    // Per elevation, how its view fits the cell (`CardAtlas::tilt`): the copy was drawn
    // `scale` times as large, `lift` higher and `shift` nearer the camera; w unused.
    fits: array<vec4<f32>, 4>,
    // The part buffer: bytes per level-sheet row, the high sheet's first byte, bytes per
    // high-sheet row; w unused.
    parts: vec4<u32>,
};
@group(3) @binding(3) var<uniform> card: CardU;

struct CardIn {
    // Position x, y, z and uniform scale.
    @location(3) place: vec4<f32>,
    // x = yaw in radians, y = blend from the first frame to the second, w = how much of the
    // card shows (1: all; less while the mid mesh fades out).
    @location(4) motion: vec4<f32>,
    // The two atlas frames (the shown elevation and direction pick their cells).
    @location(9) cells: vec4<u32>,
    @location(7) tint: vec4<f32>,
    // The way the copy stands, a unit vector.
    @location(14) up: vec4<f32>,
    // The look block (decision 0824): x the second colour, y the fade in bits 0-7, z the parts
    // the second colour takes.
    @location(15) look: vec4<u32>,
};

struct CardOut {
    @builtin(position) clip: vec4<f32>,
    // The point on the card in cell units: across (x) and up (y), as the atlas cell holds it.
    @location(0) local: vec2<f32>,
    // The two frames' cells, and the sheet: 0 level, 1 high.
    @location(1) @interpolate(flat) cells: vec3<u32>,
    // x = the shown cell's direction (yaw about up), y = frame blend, z = scale, w = how much
    // of the card shows.
    @location(2) @interpolate(flat) motion: vec4<f32>,
    @location(3) @interpolate(flat) place: vec3<f32>,
    @location(4) @interpolate(flat) tint: vec3<f32>,
    @location(5) @interpolate(flat) up: vec3<f32>,
    // The shown cell's elevation, and its tilt numbers: scale, lift, shift (`CardU::fits`).
    @location(6) @interpolate(flat) tilt: vec4<f32>,
    // The second colour, the fade and the parts it takes (`CardIn::look`).
    @location(7) @interpolate(flat) look: vec3<u32>,
};

// As `crowd_frame` in crowd.wgsl (not appended here): the shortest turn from +Y onto `up`.
fn card_frame(up: vec3<f32>) -> mat3x3<f32> {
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

// The camera of a cell seen from yaw `a` and elevation `e`, in the copy's own frame: its
// right, up on the screen and toward the camera (the cell's +X, +Y and +Z).
fn card_axes(a: f32, e: f32) -> mat3x3<f32> {
    let sa = sin(a);
    let ca = cos(a);
    let se = sin(e);
    let ce = cos(e);
    return mat3x3<f32>(
        vec3<f32>(ca, 0.0, -sa),
        vec3<f32>(-sa * se, ce, -ca * se),
        vec3<f32>(sa * ce, se, ca * ce),
    );
}

// Four vertices as a strip: bottom left, bottom right, top left, top right.
@vertex
fn vs_crowd_card(@builtin(vertex_index) corner: u32, c: CardIn) -> CardOut {
    let r = card.shape.x;
    let local = vec2<f32>(
        select(-r, r, (corner & 1u) != 0u),
        select(card.shape.y, card.shape.z, (corner & 2u) != 0u),
    );
    // The camera seen from the copy, in the copy's own frame (up is +Y there).
    let frame = card_frame(c.up.xyz);
    let to = (view.eye.xyz - c.place.xyz) * frame;
    let level = length(to.xz);
    // Its yaw (straight above, the copy's own does) and its height above the copy's level
    // (from below, the level view: the card stays upright).
    let a = select(c.motion.x, atan2(to.x, to.z), level > 1e-5);
    let e = clamp(atan2(to.y, level), 0.0, 1.5707964);
    // The nearest atlas direction and elevation. Direction d was drawn from angle d * step
    // about up from +Z.
    let directions = card.shape.w;
    let step = 6.2831853 / directions;
    let seen = a - c.motion.x;
    let d = u32(i32(round(seen / step)) % i32(directions) + i32(directions)) % u32(directions);
    var row = 0u;
    for (var i = 1u; i < u32(card.grid.w); i = i + 1u) {
        if (abs(e - card.tilts[i]) < abs(e - card.tilts[row])) {
            row = i;
        }
    }
    let tilt = card.fits[row].xyz;
    // The card faces the camera itself; the cell's picture is fitted by the shown row's tilt,
    // so a cell point (x, y, 0) is the copy's point ((x, y - lift, -shift) / scale) seen from
    // that camera.
    let p = vec3<f32>(local.x, local.y - tilt.y, -tilt.z) / tilt.x;
    let world = c.place.xyz + frame * (card_axes(a, e) * p) * c.place.w;
    var out: CardOut;
    out.clip = view.view_proj * vec4<f32>(world, 1.0);
    out.local = local;
    let nd = u32(directions);
    if (row == 0u) {
        out.cells = vec3<u32>(c.cells.xy * nd + vec2<u32>(d), 0u);
    } else {
        let rows = u32(card.grid.w) - 1u;
        out.cells = vec3<u32>((c.cells.xy * rows + vec2<u32>(row - 1u)) * nd + vec2<u32>(d), 1u);
    }
    out.motion = vec4<f32>(c.motion.x + f32(d) * step, c.motion.y, c.place.w, c.motion.w);
    out.place = c.place.xyz;
    out.tint = c.tint.rgb;
    out.up = c.up.xyz;
    out.tilt = vec4<f32>(card.tilts[row], tilt);
    out.look = c.look.xyz;
    return out;
}

// Sheet coordinates of `uv` (0 to 1 within the cell) in cell `cell` of a sheet laid out as
// `grid` (`card.grid` or `card.high`).
fn card_uv(grid: vec4<f32>, cell: u32, uv: vec2<f32>) -> vec2<f32> {
    let columns = u32(grid.x);
    let corner = vec2<f32>(f32(cell % columns), f32(cell / columns));
    return (corner + uv) * grid.yz;
}

// As in crowd.wgsl: the mid copy keeps the pixels under its share, the card the rest.
fn crowd_dither(px: vec2<f32>) -> f32 {
    return fract(52.9829189 * fract(dot(floor(px), vec2<f32>(0.06711056, 0.00583715))));
}

@fragment
fn fs_crowd_card(in: CardOut) -> @location(0) vec4<f32> {
    let r = card.shape.x;
    let high = in.cells.z != 0u;
    let grid = select(card.grid, card.high, high);
    let size = select(vec2<f32>(textureDimensions(card_color)), vec2<f32>(textureDimensions(card_high_color)), high);
    // Half a texel in from the cell's edge, so a neighbour never filters in.
    let inset = 0.5 / (grid.yz * size);
    let uv = clamp(
        vec2<f32>((in.local.x + r) / (2.0 * r), (card.shape.z - in.local.y) / (card.shape.z - card.shape.y)),
        inset,
        vec2<f32>(1.0) - inset,
    );
    let a = card_uv(grid, in.cells.x, uv);
    let b = card_uv(grid, in.cells.y, uv);
    let k = in.motion.y;
    // Explicit level, so sampling under a branch on a flat value is allowed.
    var color: vec4<f32>;
    var data: vec4<f32>;
    if (high) {
        color = mix(textureSampleLevel(card_high_color, card_samp, a, 0.0), textureSampleLevel(card_high_color, card_samp, b, 0.0), k);
        data = mix(textureSampleLevel(card_high_data, card_samp, a, 0.0), textureSampleLevel(card_high_data, card_samp, b, 0.0), k);
    } else {
        color = mix(textureSampleLevel(card_color, card_samp, a, 0.0), textureSampleLevel(card_color, card_samp, b, 0.0), k);
        data = mix(textureSampleLevel(card_data, card_samp, a, 0.0), textureSampleLevel(card_data, card_samp, b, 0.0), k);
    }
    // Empty texels are all zero, so filtered values are weighted by coverage: divide it out.
    let coverage = color.a;
    let inv = 1.0 / max(coverage, 1e-3);
    var albedo = color.rgb * inv;
    // The second colour on the parts it takes: the part of the nearer frame's texel.
    if (in.look.z != 0u) {
        let px = vec2<u32>(select(a, b, k >= 0.5) * size);
        let byte = select(0u, card.parts.y, high) + px.y * select(card.parts.x, card.parts.z, high) + px.x;
        let part = (card_parts[byte / 4u] >> ((byte % 4u) * 8u)) & 255u;
        if (part > 0u && part <= 32u && (in.look.z & (1u << (part - 1u))) != 0u) {
            let s = unpack4x8unorm(in.look.x);
            albedo = albedo * mix(vec3<f32>(1.0), s.rgb, s.a);
        }
    }
    let d = data * inv;
    let nxy = d.xy * 2.0 - 1.0;
    let n_cell = vec3<f32>(nxy, sqrt(max(1.0 - dot(nxy, nxy), 0.0)));
    let depth = (d.z - 0.5) * 2.0 * r;
    let metallic = select(0.0, 1.0, d.w >= 0.5);
    let roughness = clamp((d.w - 0.5 * metallic) / 0.49, 0.045, 1.0);
    // The cell's camera frame in the world: the shown direction and elevation, stood on up.
    let axes = card_frame(in.up) * card_axes(in.motion.x, in.tilt.x);
    let p = vec3<f32>(in.local.x, in.local.y - in.tilt.z, depth - in.tilt.w) / in.tilt.y;
    var v: VsOut;
    v.clip = in.clip;
    v.world_pos = in.place + axes * p * in.motion.z;
    v.normal = axes * n_cell;
    v.uv = vec2<f32>(0.0);
    v.base_color = vec4<f32>(albedo * in.tint, 1.0);
    v.params = vec4<f32>(metallic, roughness, 0.0, 0.0);
    v.emissive = vec4<f32>(0.0);
    v.color = vec4<f32>(1.0);
    v.value = vec4<f32>(0.0);
    let lit = lit_pixel(v, true, false, true);
    // A fading copy (decision 0824) keeps the pixels under its fade, its card the share of
    // those its mid mesh leaves; with no fade (f = 1) exactly the cross-fade test.
    let f = f32(in.look.y & 255u) / 255.0;
    let dither = crowd_dither(in.clip.xy);
    if (coverage < 0.5 || dither >= f || (in.motion.w < 1.0 && dither < (1.0 - in.motion.w) * f)) {
        discard;
    }
    return lit;
}
