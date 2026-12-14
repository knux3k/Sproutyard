// snippet: toon
// cost: about the standard material's lighting (one shadow lookup, the local-light loop); no texture reads
// use: toon_surface(s, i, bands, soft, detail), toon_step(x, bands, soft), toon_highlight(n, l, v, gloss, soft)
// Written for Sproutyard (decision 0752). Toonish but detailed: the light falls in bands
// from the smooth shape, while normal-map bumps and the texture's colour stay visible.
// Reads the lights, so it works in `surface` only.

// x from 0 to 1 in `bands` flat steps; edges `soft` wide (0 hard, 1 a smooth ramp).
fn toon_step(x: f32, bands: f32, soft: f32) -> f32 {
    let n = max(bands, 1.0);
    let y = clamp(x, 0.0, 1.0) * n;
    let lo = floor(y);
    let w = max(soft, 1e-3) * 0.5;
    let edge = smoothstep(0.5 - w, 0.5 + w, y - lo);
    return min((lo + edge) / n, 1.0);
}

// A highlight with a sharp edge: 0 or 1 with a soft rim; gloss 0 broad, 1 a small spot.
fn toon_highlight(n: vec3<f32>, l: vec3<f32>, v: vec3<f32>, gloss: f32, soft: f32) -> f32 {
    let h = normalize(l + v);
    let e = exp2(9.0 * clamp(gloss, 0.0, 1.0) + 3.0);
    let t = pow(max(dot(n, h), 0.0), e);
    let w = max(soft, 1e-3) * 0.25;
    return smoothstep(0.5 - w, 0.5 + w, t);
}

// Lights the surface in bands and sets `unlit`, so the engine adds only emissive, fog and
// tone mapping. bands: steps of the main light (2 to 4 read as toon); soft: edge width 0
// to 1; detail: how much of the normal map's bumps show inside a band (0 flat, 1 full).
// Shadows, the sky's light and point and spot lights all count; metals and roughness
// change the highlight.
fn toon_surface(s: ptr<function, Surface>, i: SurfaceIn, bands: f32, soft: f32, detail: f32) {
    let n = (*s).normal;
    let ng = i.normal;
    let v = normalize(i.eye - i.world_pos);
    let l = main_light_direction();
    let shadow = main_light_shadow(i.world_pos, ng);
    // The bands follow the smooth shape; the mapped normal adds its bumps on top.
    let shape = max(dot(ng, l), 0.0) * shadow;
    let bumps = (dot(n, l) - dot(ng, l)) * shadow * clamp(detail, 0.0, 1.0);
    let direct = clamp(toon_step(shape, bands, soft) + bumps, 0.0, 1.0);
    // Point and spot lights in the same bands, by their strongest channel.
    let local = local_light_diffuse(i.world_pos, n, ng);
    let peak = max(local.r, max(local.g, local.b));
    let local_banded = select(vec3<f32>(0.0), local * (toon_step(min(peak, 1.0), bands, soft) / max(min(peak, 1.0), 1e-4)), peak > 0.0);
    let albedo = (*s).base_color.rgb;
    let diffuse = albedo * (1.0 - 0.8 * (*s).metallic);
    let gloss = 1.0 - (*s).roughness;
    let spot = toon_highlight(n, l, v, gloss, soft) * shadow * (0.6 * gloss);
    let spec_color = mix(vec3<f32>(1.0), albedo, (*s).metallic);
    let lit = diffuse * (sky_light(n) + main_light_color() * direct + local_banded) + spec_color * main_light_color() * spot;
    (*s).base_color = vec4<f32>(lit, (*s).base_color.a);
    (*s).unlit = 1.0;
}
