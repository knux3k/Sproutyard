# Game shaders

How a game draws a model with its own shader code (decision 0181). Read only for that task.

## Use

1. Write WGSL with a `surface` function, a `vertex` function, or both (contract below).
2. Put it in a `.wgsl` file next to the scene, or store it from Rust:
   `GameShaders::set_in(world, "water", SOURCE)` (`engine_core::shader`).
3. Give the entity `ShaderMaterial { shader, params, textures }` next to its `Model`:
   `shader` is the stored name or the file path (relative to the scene file); `params` up to 16
   numbers; `textures` up to 4 images (PNG paths or `builtin:` images). `Material`, if
   present, still sets the starting color, metallic and roughness. Bulk draws take
   `BulkDraw::shader`, and `BulkDraw::values` gives each copy its own `vec4` (decision 0402):
   a colour, a glow, a state or a phase, read as `value` below; copies past the end read
   zero.
   A model whose parts need different shaders, one entity for all, names a material map
   instead: shaders by material name, one draw per entry (docs/ai/CAD.md, decision 0795).
4. Errors (unknown name, compile error, bad option) are `render.shader` diagnostics; the
   message gives the line where the game source starts in the composed shader.

Examples: `examples/shaders/*.wgsl`, scene `examples/game-shader.scene.json`.

## Contract

The engine runs its standard material first, then calls `surface` to change the result, then
lights it. So a shader sets only what it changes, and lights, shadows, environment, fog,
tone mapping and bloom still apply.

```wgsl
fn surface(s: ptr<function, Surface>, i: SurfaceIn) { ... }   // optional
fn vertex(v: ptr<function, Vertex>) { ... }                    // optional
```

| Type | Fields |
| --- | --- |
| `Surface` (read and write) | `base_color: vec4` (linear rgb, alpha), `metallic: f32`, `roughness: f32`, `normal: vec3` (world, normalized, facing the viewer), `emissive: vec3` (added after lighting), `unlit: f32` (> 0.5: result is `base_color.rgb + emissive`; starts at 1 on a glTF unlit material) |
| `SurfaceIn` | `world_pos: vec3`, `normal: vec3` (geometric), `uv: vec2`, `color: vec4` (vertex color, white if none; a STEP model's baked wear, `CAD.md`), `eye: vec3`, `time: f32` (game seconds), `value: vec4` (the bulk copy's value as `vertex` left it; zero for other draws) |
| `Vertex` (read and write, world space) | `position: vec3`, `normal: vec3` (need not be normalized), `uv`, `color`, `base_color`, `params` (instance values), `time: f32`, `value: vec4` (the bulk copy's `BulkDraw::values` entry; zero for other draws) |

Bindings available to both functions: `game.params[k]` (`vec4`, `k` 0 to 3: material numbers
`4k` to `4k+3`), `game_frame.values[i]` (`vec4`, `i` 0 to 15, set once per frame by the game), `tex0` to `tex3` (`texture_2d<f32>`, white when not given, sampled as sRGB
color; `game:<name>` binds an image made in code, decision 0184), `game_samp` (linear,
repeating; read pixel art with `textureLoad`). Use `textureSampleLevel` in `vertex`. Everything in
`crates/engine-render/src/shaders/pbr.wgsl` is visible too (for example `PI`, `view`;
`view.viewport` is the image's width, height, 1 / width, 1 / height in pixels, decision 0711, for
widths held in pixels).

### Your own lighting (decision 0706)

To light a model your own way (toon bands, a painted look), compute the colour in `surface`,
write it to `base_color` and set `unlit` to 1. Fog and tone mapping still apply. Read the
scene's lights only through these functions (fragment stage); never read `lights.*` directly,
because the engine will change how it stores lights:

| Function | Returns |
| --- | --- |
| `main_light_direction()` | direction toward the first directional light (zero if none) |
| `main_light_color()` | its color times illuminance (zero if none) |
| `main_light_shadow(p, n)` | how much of it reaches world point `p` with geometric normal `n`, 0 to 1 (shadow map and the shade of `Clouds`; 1 when neither) |
| `weather_wetness()` | how wet surfaces look under `Precipitation`, 0 dry to 1 soaked (0 under snow; indoors too) |
| `sky_light(n)` | ambient or environment light on a surface facing `n` (albedo times this = diffuse ambient) |
| `local_light_diffuse(p, n, n_geo)` | every point and spot light as plain Lambert, with falloff, cone and shadows |

A shader that sets `unlit` gets no contact shade: `AmbientOcclusion` darkens only the engine's own
ambient light. Its pass is still paid for, so leave the resource out of a scene where nothing is
lit by the engine. If it sets every value of `Surface` too, add `// @own_material`.

Values that change once per frame and that every shader needs (time of day, a planet's centre,
a lamp) go in the resource `GameShaderFrame { values: [[f32; 4]; 64] }` (decision 0709); read them as
`game_frame.values[i]` in `vertex` and `surface` alike. Missing, they are zero.

Options are comment lines anywhere in the source:

| Line | Effect |
| --- | --- |
| `// @blend alpha` | mixed by `base_color.a`, drawn after opaque models, no depth write, casts no shadow |
| `// @blend additive` | added to what is behind (glow, holograms), same rules as alpha |
| `// @double_sided` | back faces drawn too |
| `// @cull front` | only back faces drawn (inverted-hull outlines; decision 0711); not with `double_sided` |
| `// @no_shadows` | an opaque shader that casts no shadow |
| `// @no_fog` | distance fog leaves it alone (sky domes, far backdrops that paint their own horizon; decision 0182) |
| `// @still` | the `vertex` function moves nothing: it only works out colours, normals or uvs (decision 0955). The model then keeps its contact shade; see below the table |
| `// @own_material` | `surface` makes the whole material (decision 0994): `Surface` starts from the instance's numbers (`Material`, `Tint`, vertex colour, its glow), none of the material's images are read, and its alpha cutoff cuts nothing. For shaders that set every value themselves: hidden pixels then cost little. `discard` in `surface` still cuts, and costs that gain. Needs a `surface` function |
| `// @backdrop` | an opaque backdrop (sky dome, far scenery): its draws come after every other opaque draw, so its shader runs only where nothing covers it (decision 0714). Same picture, less cost |
| `// @cut_shadows` | an opaque shader whose shadow is cut where `surface` discards or alpha falls under the material's cutoff: leaves cast leaf shapes (decision 0596). In shadow maps `Surface` starts from the tinted base colour; lighting functions see no shadow maps there |
| `// @sorted` | a blended shader's copies are sorted back to front with the standard see-through draws, one draw per copy (decision 0596). Without it they follow those in one draw per group |
| `// @scene_depth` | a blended shader reads the opaque scene behind it: `scene_gap(i.world_pos)` is the meters along the eye ray to it, `SCENE_GAP_NONE` with only sky behind; fade where water meets the ground with `clamp(scene_gap(i.world_pos) / k, 0.0, 1.0)`. Takes tex3's place; a frame with one splits its world pass as soft particles do (decision 0870); a headset that draws both eyes in one pass still does, reading a two-layer copy (decision 0872) |
| `// @texture texN data` | slot N (0 to 3) is read as numbers with `textureLoad`: any game image, 32-bit floats included; `game_samp` may not sample it (decision 0596) |
| `// @texture texN layers` | slot N is a `texture_2d_array<f32>` (`textureLoad(t, p, layer, 0)`, `textureSampleLevel(t, s, uv, layer, 0.0)`); both words may follow one slot |

| `// @include <name>` | pastes a snippet once, before your source (next section); also in post and sky shaders |

A `vertex` function also runs in shadow passes, so moved vertices cast moved shadows. An opaque
model with one is left out of the depth passes behind `AmbientOcclusion` (contact shade),
`scene_gap` and soft particles, since they draw the mesh unmoved: ground shaded this way loses
the soft shade under things. When the function moves nothing, say so with `// @still`: the model
is in those passes again and casts through the standard shadow pipeline (one pipeline fewer).
A position a still shader writes is put back, so it cannot disagree with them; take the line
out to move vertices. The line without a `vertex` function is an error.

## Snippet library (decision 0751)

Name a ready effect instead of writing it: `// @include color` pastes the snippet `color`
once, between the engine's code and yours, so your line numbers do not move. A snippet may
include others; each is pasted once. Names: a library snippet below; `game:<name>`, a source
your module stored with `GameShaders::set` (changing it rebuilds every shader that includes
it); or a `.wgsl` file relative to the scene (reloaded with the shader). A compile error
inside a snippet names it and its line. Library snippets prefix every name with their own
(`color_luma`), have no bindings and state their cost; a snippet of your own should do the
same. Some read the lights (the table under "Your own lighting"), so they work only in
`surface`.

| Snippet | What it gives | Main functions |
| --- | --- | --- |
| `color` | colour maths, no texture reads | `color_luma`, `color_to_linear`, `color_to_srgb`, `color_hsv`, `color_from_hsv`, `color_saturate`, `color_palette` |
| `dissolve` | burn away along noise with a glowing edge (add `// @cut_shadows`) | `dissolve_cut(s, n, amount, edge, glow)`, `dissolve_noise(p)` |
| `gradient` | gradient maps: a value picks a colour on a ramp | `gradient_3(x, a, b, c)`, `gradient_image(t, samp, x)`, `gradient_light(s, i)` |
| `matcap` | a lit-sphere image instead of lights (clay, chrome, painted) | `matcap_surface(s, i, tex1, game_samp, strength)`, `matcap_uv`, `matcap_color` |
| `noise` | seeded noise, same number on every machine (decision 0750) | `noise_value2/3` (0..1), `noise_gradient2/3` (-1..1), `noise_cellular2/3` (F1, F2), `noise_fbm2/3`, `noise_gfbm2/3` (octaves 1..8), `noise_warp2`, `noise_hash2/3`, `noise_pcg` |
| `outline` | inverted-hull outline: a second model with `// @cull front` | `outline_push(v, width)` or `outline_push_far(v, width, near)` in `vertex`, `outline_color(s, color)` |
| `rim` | light round the silhouette; hit or selection flash | `rim_light(s, i, color, width, soft)`, `rim_flash(s, i, color, k)`, `rim_amount` |
| `sdf` | signed distances of shapes, combine, pixel cover (decision 0750) | `sdf_circle/box/round_box/segment/ring/triangle`, `sdf_sphere3/box/round_box/capsule/torus`, `sdf_union/subtract/intersect`, `sdf_smooth_union/subtract/intersect`, `sdf_cover`, `sdf_outline` |
| `toon` | toonish but detailed light: bands from the shape, normal-map bumps and texture kept, shadows, sky and local lights, sharp highlight; sets `unlit` | `toon_surface(s, i, bands, soft, detail)`, `toon_step`, `toon_highlight` |

### Images of numbers, layers and smaller levels (decision 0596)

`GameImages::set_layout(name, image, ImageLayout { format, layers, levels })` stores an image
that a game shader slot binds as `game:<name>`. `format`: `Rgba8` (sRGB colour, as `set`),
`R16Float`, `Rg16Float`, `Rgba16Float` (halves) or `R32Float`, `Rg32Float`, `Rgba32Float`:
numbers, never sRGB, read as stored. `GameImage::from_f32(w, h, format, &values)` packs them
(little-endian, layer after layer). `layers` 1 to 256 of one size; `levels: true` makes every
smaller level on the GPU each time the image is stored or updated, so it does not shimmer far
away (`game_samp` blends between levels). Limits, checked when stored: each side 1 to 2048,
at most 256 MiB in all. A 32-bit image needs a `data` slot, a layered one a `layers` slot;
sprites, UI and world quads take only one layer of `Rgba8`. A mistake is a `render.shader`
diagnostic. Example: a 32-bit height image read with `textureLoad` paints a slope in
`crates/engine-render/tests/game_shader_gaps.rs`.

## Post shaders (decision 0389)

A full-screen pass over the scene light, before bloom and the other post effects (page
`.claude/skills/sproutyard-light-scene/post-effects.md`). Resource
`PostShader { shader, params }`: `shader` is a name stored in `GameShaders` or a `.wgsl` file
relative to the scene; `params` up to 16 numbers, read as `post_params.values[k]` (`vec4`,
numbers `4k` to `4k+3`). The source defines one function:

```wgsl
fn post(i: PostIn) -> vec3<f32> { ... }   // the new linear scene light at this pixel
```

| Name | What it is |
| --- | --- |
| `PostIn` | `uv: vec2` (0 to 1, top left 0), `pixel: vec2` (pixel centre), `size: vec2` (width, height in pixels), `color: vec3` (linear scene light here, before exposure and bloom), `depth: f32` (depth buffer value, 0 near to 1 far plane and sky), `time: f32` (game seconds) |
| `scene_color(p: vec2<i32>)` | scene light at another pixel (clamped to the image) |
| `scene_color_uv(uv: vec2<f32>)` | the same between pixels (bilinear) |
| `scene_depth(p: vec2<i32>)` | depth at another pixel; distance = `near * far / (far - depth * (far - near))` with the camera's planes (pass them in `params`) |
| `post_params.size`, `post_params.time` | as in `PostIn` |

The result is clamped at 0; values above 1 are fine (bloom and the tone curve follow).
Sprites and UI are drawn later and never pass through it. Errors are `render.shader`
diagnostics naming `PostShader`; the frame is drawn without the pass until it compiles.
Example: `examples/shaders/ink-outline.wgsl` (outlines where depth jumps), in
`examples/post-effects.scene.json`.

## Game skies (decision 0394)

`Sky { kind: "Shader", shader }` draws the background with your own function (page
`.claude/skills/sproutyard-light-scene/sky.md` for the resource). `shader` is a name stored
in `GameShaders` or a `.wgsl` file relative to the scene. The source defines:

```wgsl
fn sky(i: SkyIn) -> vec3<f32> { ... }   // linear light seen looking along i.dir
```

| Name | What it is |
| --- | --- |
| `SkyIn` | `dir: vec3` (world, normalized), `sun: vec3` (toward the sun), `sun_color: vec3` (first directional light's colour times illuminance), `day: f32` (1 day, 0 night), `hours: f32` (`TimeOfDay`, -1 without), `time: f32` (game seconds) |
| `sky_atmosphere(d, sun)`, `sky_gradient(d, sun)` | the engine's skies, to build on (the `Sky` colours and `haze` apply) |
| `sky_stars(d, sun)`, `sky_discs(d, sun)` | stars at night; sun and moon discs (`sun_size_degrees`) |

The result is times `Sky.intensity`, then fogged and tone mapped like the rest. With
`Environment { image: "" }` the scene is lit by the `Sky` gradient colours, not by the
shader. Errors are `render.shader` diagnostics naming `Sky`; nothing is drawn behind the
scene until it compiles. Example: `examples/shaders/sky-bands.wgsl` in
`examples/sky-shader.scene.json`.

## Limits (v1)

- Morphed glTF parts keep the standard shader. Skinned parts (glTF and skinned game meshes,
  decision 0185) get a skinned variant of the game shader; its `vertex` function does not run
  in shadow passes.
- Blended draws are sorted between objects only with `// @sorted`, by distance to each copy's
  origin, so two objects that cross may still show one wrong half.
- Cut shadows (`// @cut_shadows`) are for rigid parts: skinned game-shaded parts cast solid
  shadows. On a cut-out model (alpha mode
  MASK) with `AntiAliasing.cutouts` under multisampling, an opaque game shader draws with
  alpha to coverage (REN-2): the edge comes from the texture's alpha, read before `surface`
  runs. Skinned game-shaded parts and its one-pass stereo form keep the hard cut.
- `// @scene_depth` shaders have three texture slots, and their skinned draws use the
  standard skinned shader. Probe captures draw them whole.
- A post shader has no textures of its own and reads no `game_frame` values yet.
- In ray-traced frames (decision 0090) game-shaded draws use the standard shadow maps, not
  ray-traced shadows, and game meshes are left out of the ray-traced scene.
