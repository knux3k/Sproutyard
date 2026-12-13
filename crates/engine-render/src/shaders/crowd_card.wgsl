// Far crowd copies as image cards (decision 0469). Appended to pbr.wgsl (same view, lights and
// lighting); group 2 is the plain material (white textures), group 3 the bake's card atlas.
// A card is two triangles standing on the copy's up axis and turned toward the camera. It
// shows the atlas cell of the direction nearest the camera's, seen from the copy, at the two
// atlas frames around the copy's clip time, blended. The cell's normal and depth rebuild the
// surface point, so the card is lit like the mesh it stands for.

@group(3) @binding(0) var card_color: texture_2d<f32>;
@group(3) @binding(1) var card_data: texture_2d<f32>;
@group(3) @binding(2) var card_samp: sampler;

struct CardU {
    // Half width, bottom and top of the card in model units; directions round the copy.
    shape: vec4<f32>,
    // Cells across one row; one cell's width and height as a share of the atlas; unused.
    grid: vec4<f32>,
};
@group(3) @binding(3) var<uniform> card: CardU;

struct CardIn {
    // Position x, y, z and uniform scale.
    @location(3) place: vec4<f32>,
    // x = yaw in radians, y = blend from the first frame to the second, w = how much of the
    // card shows (1: all; less while the mid mesh fades out).
    @location(4) motion: vec4<f32>,
    // Atlas cell of each of the two frames seen from direction 0 (the direction is added).
    @location(9) cells: vec4<u32>,
    @location(7) tint: vec4<f32>,
};

struct CardOut {
    @builtin(position) clip: vec4<f32>,
    // The point on the card in model units: across (x) and up (y).
    @location(0) local: vec2<f32>,
    @location(1) @interpolate(flat) cells: vec2<u32>,
    // x = the turn from the cell's camera space to the world, y = frame blend, z = scale,
    // w = how much of the card shows.
    @location(2) @interpolate(flat) motion: vec4<f32>,
    @location(3) @interpolate(flat) place: vec3<f32>,
    @location(4) @interpolate(flat) tint: vec3<f32>,
};

// Turns `v` about +Y by the angle with cosine `cs` and sine `sn` (as `crowd_point`).
fn card_turn(v: vec3<f32>, cs: f32, sn: f32) -> vec3<f32> {
    return vec3<f32>(cs * v.x + sn * v.z, v.y, cs * v.z - sn * v.x);
}

// Four vertices as a strip: bottom left, bottom right, top left, top right.
@vertex
fn vs_crowd_card(@builtin(vertex_index) corner: u32, c: CardIn) -> CardOut {
    let r = card.shape.x;
    let local = vec2<f32>(
        select(-r, r, (corner & 1u) != 0u),
        select(card.shape.y, card.shape.z, (corner & 2u) != 0u),
    );
    // Level direction toward the camera; straight above, any direction does.
    var to = view.eye.xyz - c.place.xyz;
    to.y = 0.0;
    let len = length(to);
    if (len > 1e-5) {
        to = to / len;
    } else {
        to = vec3<f32>(0.0, 0.0, 1.0);
    }
    let right = vec3<f32>(to.z, 0.0, -to.x);
    let world = c.place.xyz + (right * local.x + vec3<f32>(0.0, local.y, 0.0)) * c.place.w;
    // The camera's direction seen from the copy (its own turn taken off), to the nearest
    // atlas direction. Direction d was drawn from angle d * step about +Y from +Z.
    let directions = card.shape.w;
    let step = 6.2831853 / directions;
    let seen = atan2(to.x, to.z) - c.motion.x;
    let d = u32(i32(round(seen / step)) % i32(directions) + i32(directions)) % u32(directions);
    var out: CardOut;
    out.clip = view.view_proj * vec4<f32>(world, 1.0);
    out.local = local;
    out.cells = c.cells.xy + vec2<u32>(d);
    out.motion = vec4<f32>(c.motion.x + f32(d) * step, c.motion.y, c.place.w, c.motion.w);
    out.place = c.place.xyz;
    out.tint = c.tint.rgb;
    return out;
}

// Atlas coordinates of `uv` (0 to 1 within the cell) in cell `cell`.
fn card_uv(cell: u32, uv: vec2<f32>) -> vec2<f32> {
    let columns = u32(card.grid.x);
    let corner = vec2<f32>(f32(cell % columns), f32(cell / columns));
    return (corner + uv) * card.grid.yz;
}

// As in crowd.wgsl: the mid copy keeps the pixels under its share, the card the rest.
fn crowd_dither(px: vec2<f32>) -> f32 {
    return fract(52.9829189 * fract(dot(floor(px), vec2<f32>(0.06711056, 0.00583715))));
}

@fragment
fn fs_crowd_card(in: CardOut) -> @location(0) vec4<f32> {
    let r = card.shape.x;
    let size = vec2<f32>(textureDimensions(card_color));
    // Half a texel in from the cell's edge, so a neighbour never filters in.
    let inset = 0.5 / (card.grid.yz * size);
    let uv = clamp(
        vec2<f32>((in.local.x + r) / (2.0 * r), (card.shape.z - in.local.y) / (card.shape.z - card.shape.y)),
        inset,
        vec2<f32>(1.0) - inset,
    );
    let a = card_uv(in.cells.x, uv);
    let b = card_uv(in.cells.y, uv);
    let k = in.motion.y;
    let color = mix(textureSampleLevel(card_color, card_samp, a, 0.0), textureSampleLevel(card_color, card_samp, b, 0.0), k);
    let data = mix(textureSampleLevel(card_data, card_samp, a, 0.0), textureSampleLevel(card_data, card_samp, b, 0.0), k);
    // Empty texels are all zero, so filtered values are weighted by coverage: divide it out.
    let coverage = color.a;
    let inv = 1.0 / max(coverage, 1e-3);
    let albedo = color.rgb * inv;
    let d = data * inv;
    let nxy = d.xy * 2.0 - 1.0;
    let n_cell = vec3<f32>(nxy, sqrt(max(1.0 - dot(nxy, nxy), 0.0)));
    let depth = (d.z - 0.5) * 2.0 * r;
    let metallic = select(0.0, 1.0, d.w >= 0.5);
    let roughness = clamp((d.w - 0.5 * metallic) / 0.49, 0.045, 1.0);
    let cs = cos(in.motion.x);
    let sn = sin(in.motion.x);
    var v: VsOut;
    v.clip = in.clip;
    v.world_pos = in.place + card_turn(vec3<f32>(in.local.x, in.local.y, depth), cs, sn) * in.motion.z;
    v.normal = card_turn(n_cell, cs, sn);
    v.uv = vec2<f32>(0.0);
    v.base_color = vec4<f32>(albedo * in.tint, 1.0);
    v.params = vec4<f32>(metallic, roughness, 0.0, 0.0);
    v.emissive = vec4<f32>(0.0);
    v.color = vec4<f32>(1.0);
    v.value = vec4<f32>(0.0);
    let lit = lit_pixel(v, true, false);
    if (coverage < 0.5 || (in.motion.w < 1.0 && crowd_dither(in.clip.xy) < 1.0 - in.motion.w)) {
        discard;
    }
    return lit;
}
