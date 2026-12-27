// The whole picture: the tank's glass, what is in it, and the light it gives. The four
// pictures come from paint() in jobs/fluid.job.ts.
//   params[0]: cells across, cells up, heat view (0 or 1), height of the view in world units
//   params[1]: the tank's centre x, y and half width, half height in the world
//   params[2]: brush x, y (cells), radius (0 hides it)
// @no_shadows
// @no_fog
// @include noise

fn lin(c: vec3<f32>) -> vec3<f32> { return pow(max(c, vec3(0.0)), vec3(2.2)); }
fn raw(c: vec4<f32>) -> vec4<f32> { return vec4(pow(max(c.rgb, vec3(0.0)), vec3(0.4545)), c.a); }

// Soft reads: nine taps, so the grains the fluid is made of run together.
fn soft(t: texture_2d<f32>, uv: vec2<f32>, px: vec2<f32>) -> vec4<f32> {
  var s = textureSampleLevel(t, game_samp, uv, 0.0) * 4.0;
  s += textureSampleLevel(t, game_samp, uv + vec2(px.x, 0.0), 0.0) * 2.0;
  s += textureSampleLevel(t, game_samp, uv - vec2(px.x, 0.0), 0.0) * 2.0;
  s += textureSampleLevel(t, game_samp, uv + vec2(0.0, px.y), 0.0) * 2.0;
  s += textureSampleLevel(t, game_samp, uv - vec2(0.0, px.y), 0.0) * 2.0;
  s += textureSampleLevel(t, game_samp, uv + px, 0.0);
  s += textureSampleLevel(t, game_samp, uv - px, 0.0);
  s += textureSampleLevel(t, game_samp, uv + vec2(px.x, -px.y), 0.0);
  s += textureSampleLevel(t, game_samp, uv + vec2(-px.x, px.y), 0.0);
  return s / 16.0;
}

// The walls are the upper half of their picture; the light is the lower.
fn wall_uv(uv: vec2<f32>, cells: vec2<f32>) -> vec2<f32> {
  return vec2(uv.x, clamp(uv.y, 0.5 / cells.y, 1.0 - 0.9 / cells.y) * 0.5);
}

fn heat_colour(h: f32) -> vec3<f32> {
  var c = mix(vec3(0.75, 0.95, 1.0), vec3(0.1, 0.3, 0.95), smoothstep(0.0, 0.25, h));
  c = mix(c, vec3(0.14, 0.1, 0.3), smoothstep(0.25, 0.31, h));
  c = mix(c, vec3(0.65, 0.1, 0.5), smoothstep(0.33, 0.45, h));
  c = mix(c, vec3(0.98, 0.42, 0.1), smoothstep(0.45, 0.6, h));
  c = mix(c, vec3(1.0, 0.85, 0.2), smoothstep(0.6, 0.78, h));
  return mix(c, vec3(1.0, 1.0, 0.92), smoothstep(0.78, 0.97, h));
}

fn surface(s: ptr<function, Surface>, i: SurfaceIn) {
  let p0 = game.params[0];
  let p1 = game.params[1];
  let p2 = game.params[2];
  let cells = p0.xy;
  let at = (i.world_pos.xy - p1.xy) / p1.zw;               // -1 to 1 across the tank
  let uv = clamp(vec2(at.x * 0.5 + 0.5, 0.5 - at.y * 0.5), vec2(0.0), vec2(1.0));
  let cell = vec2(uv.x, 1.0 - uv.y) * cells;
  let px = 1.0 / (cells * 2.0);
  let edge = vec2(1.0) - abs(at);
  let one = p1.z * 2.0 / cells.x;                           // a cell, in world units
  let pixel = p0.w * view.viewport.w / one;                 // a screen pixel, in cells
  let outside = max(abs(at.x) - 1.0, abs(at.y) - 1.0) > 0.0;

  // The bench behind the tank (the colour the buttons lie on), and the tank's own back wall
  // with a faint scale.
  var bench = lin(vec3(0.063, 0.086, 0.110));
  var back = lin(mix(vec3(0.09, 0.13, 0.17), vec3(0.17, 0.235, 0.285), uv.x * 0.25 + (1.0 - uv.y) * 0.7));
  let ten = abs(fract(cell / 10.0 + 0.5) - 0.5) * 10.0;
  back += vec3(0.009, 0.014, 0.018) * (1.0 - smoothstep(0.0, 0.1 + pixel, min(ten.x, ten.y)));

  // Everything is read before any branch.
  let w = soft(tex3, wall_uv(uv, cells), vec2(0.33, 0.165) / cells);
  let m = soft(tex0, uv, px * 1.4);
  // Fluid runs right up to a wall, which has no fluid in it to count.
  let room = 1.0 - 0.55 * clamp(w.a, 0.0, 1.0);
  let up = textureSampleLevel(tex0, game_samp, uv - vec2(0.0, px.y * 2.2), 0.0).a;
  let dn = textureSampleLevel(tex0, game_samp, uv + vec2(0.0, px.y * 2.2), 0.0).a;
  let lf = textureSampleLevel(tex0, game_samp, uv - vec2(px.x * 2.2, 0.0), 0.0).a;
  let rt = textureSampleLevel(tex0, game_samp, uv + vec2(px.x * 2.2, 0.0), 0.0).a;
  let q = raw(soft(tex1, uv, px));
  let g = (soft(tex2, uv, px * 1.1) + soft(tex2, uv, px * 2.3)) * 0.5;                       // flame, paleness, -, amount

  // Light from what glows, spread by the job into the lower half of the walls' picture.
  let far = textureSampleLevel(tex3, game_samp, vec2(uv.x, 0.5 + clamp(uv.y, 0.6 / cells.y, 1.0 - 0.6 / cells.y) * 0.5), 0.0);
  let lamp = far.r;
  let light = vec3(1.0, 0.36, 0.1) * lamp * 0.55;
  back += light * 0.75;
  bench += light * 0.25;

  // Matter: an edge where there is enough of it, lit from above.
  let cover = m.a / room;
  let aa = 0.05 + 0.05 * clamp(pixel, 0.0, 1.0);
  let body = smoothstep(0.33 - aa, 0.33 + aa, cover);
  let inner = smoothstep(0.33, 0.8, cover);
  let n = vec2(lf - rt, dn - up);                           // out of the fluid
  let slope = clamp(length(n), 0.0, 1.0);
  let top = clamp(n.y * 1.2, 0.0, 1.0) * (1.0 - inner * 0.75);
  let low = clamp(-n.y * 0.9 + abs(n.x) * 0.25, 0.0, 1.0);
  let base = m.rgb / max(m.a, 0.05);
  let hot = q.a;
  let stiff = smoothstep(0.35, 0.65, q.g);
  var mat = base * mix(0.62, 1.0, inner);
  mat *= 0.82 + 0.28 * (1.0 - uv.y);
  // A bright line where the surface meets the air, a dark one underneath.
  mat = mix(mat, mat * 1.25 + vec3(0.09, 0.11, 0.13) * (1.0 - hot), top * mix(0.85, 0.5, stiff));
  mat *= 1.0 - low * mix(0.3, 0.45, stiff);
  // Slow light moving through clear fluids.
  let sway = noise_gradient2(vec2(cell.x * 0.13 + i.time * 0.25, cell.y * 0.13 - i.time * 0.17))
    + 0.5 * noise_gradient2(vec2(cell.x * 0.3 - i.time * 0.3, cell.y * 0.3 + i.time * 0.21));
  mat *= 1.0 + sway * 0.13 * (1.0 - stiff) * (1.0 - hot);
  mat = mix(mat, vec3(0.8, 0.93, 1.0), clamp(q.b * 0.5, 0.0, 0.5));
  // Powder and slush: grains, some light, some dark. Bricks are all stiff, liquids not at all.
  let loose = smoothstep(0.08, 0.3, q.g) * (1.0 - smoothstep(0.62, 0.85, q.g));
  let speck = fract(sin(dot(floor(cell * 3.0), vec2(12.9898, 78.233))) * 43758.547);
  mat *= 1.0 + loose * (speck - 0.5) * 0.5;
  // Lava: its own light, with darker skin drifting on it.
  let skin = smoothstep(0.05, 0.55, noise_gradient2(cell * 0.22 + vec2(i.time * 0.06, sway * 0.6)) + (1.0 - inner) * 0.7 - hot * 0.25);
  mat = mix(mat, base * mix(1.35, 0.5, skin) + vec3(0.25, 0.05, 0.0) * hot, clamp(hot * 1.4, 0.0, 1.0));
  mat += light * 0.35 * (1.0 - hot);
  var c = mix(back, mat, body * mix(0.93, 1.0, max(stiff, hot)));

  // Gas over it: steam, smoke, cold mist, bubbles, fire.
  let amount = clamp(g.a, 0.0, 1.0);
  let wisp = 0.72 + 0.5 * noise_gradient2(cell * 0.35 - vec2(0.0, i.time * 1.4));
  let light_gas = clamp(g.g / max(g.a, 0.02), 0.0, 1.0);
  let burning = clamp(g.r / max(g.a, 0.02), 0.0, 1.0);
  let pale = mix(vec3(0.012, 0.012, 0.015), mix(vec3(0.62, 0.7, 0.76), vec3(0.25, 0.5, 0.85), smoothstep(0.24, 0.12, q.r)), light_gas);
  let fog = amount * wisp * mix(0.8, 0.62, light_gas);
  c = mix(c, pale + light * 0.5, clamp(fog * (1.0 - burning), 0.0, 0.85));
  let f = clamp(g.r * (0.8 + 0.6 * wisp), 0.0, 1.3);
  let fire = mix(vec3(0.75, 0.07, 0.01), mix(vec3(1.0, 0.42, 0.04), vec3(1.0, 0.92, 0.5), smoothstep(0.5, 1.1, f)), smoothstep(0.1, 0.55, f));
  c = mix(c, fire, smoothstep(0.05, 0.35, f));

  // Wind from the fans: thin streaks that run with it.
  let blow = pow(far.gb, vec2(0.885)) * 2.0 - 1.0;
  // One direction, of the 24 a fan can have, for a whole gust, or the streaks would break up.
  let gust = length(blow);
  let turned = round(atan2(blow.y, blow.x + 0.00001) * 3.8197186) / 3.8197186;
  let way = vec2(cos(turned), sin(turned));
  let streak = noise_gradient2(vec2(dot(cell, way) * 0.11 - i.time * 3.2, dot(cell, vec2(-way.y, way.x)) * 1.1));
  c = mix(c, vec3(0.55, 0.85, 0.85), smoothstep(0.12, 0.5, streak) * smoothstep(0.08, 0.5, gust) * mix(0.5, 0.2, body) * (1.0 - p0.z));

  // Walls stand in front.
  let wa = smoothstep(0.42, 0.42 + 0.16 + pixel * 0.3, w.a);
  let wc = w.rgb / max(w.a, 0.05);
  let wl = textureSampleLevel(tex3, game_samp, wall_uv(uv - vec2(0.0, 0.7) / cells, cells), 0.0).a;
  let special = clamp(max(wc.r - wc.b, wc.b - wc.r) * 2.0, 0.0, 1.0);
  let pulse = 1.0 + special * 0.12 * sin(i.time * 2.4);
  c = mix(c, (wc * (0.8 + 0.35 * (w.a - wl)) + light * 0.3) * pulse, wa);

  // Heat view: temperature alone, with the shapes left faintly in it.
  let h = lin(heat_colour(q.r)) * (0.72 + 0.28 * max(body, wa)) + vec3(0.05) * top * body;
  c = mix(c, h, p0.z);

  // The brush.
  let ring = abs(distance(cell, p2.xy) - p2.z);
  c = mix(c, vec3(0.9), (1.0 - smoothstep(pixel, pixel * 2.2, ring)) * step(0.1, p2.z) * 0.7);

  // Glass: a rounded rim and a long soft reflection.
  let rim = min(edge.x * p1.z, edge.y * p1.w) / one;
  c += vec3(0.004, 0.006, 0.007) * smoothstep(0.02, 0.0, abs(at.x + 0.8 + at.y * 0.05) - 0.035) * (1.0 - p0.z);
  let shade = exp(-max(-rim, 0.0) * 0.35);
  c = select(c, bench * (1.0 - 0.25 * shade), outside);
  (*s).base_color = vec4(c, 1.0);
  (*s).emissive = vec3(0.0);
  (*s).unlit = 1.0;
}
