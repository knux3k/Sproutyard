# Roadmap: how the picture looks, second page: baked light and the shader library (REN)

Part of [ROADMAP.md](../ROADMAP.md). Read "Take a package" there, then "Area rules" here and
your package only. Started 2026-12-13 when [rendering.md](rendering.md) had reached the size
limit. These packages come from a desk study of shader techniques for game makers (the owner
chose on 2026-12-13 to take the first three into the current queue and the rest after 1.0).
Decision numbers: the area's own are used; these packages take numbers from 0705 up ("other
new work"), named on their `Decision numbers` line. REN-11 moved here from rendering.md
when that page reached its limit, with its own numbers.

## Area rules

The rules of [rendering.md](rendering.md) apply, and:

- A snippet is WGSL text in `crates/engine-render/src/shaders/lib/<name>.wgsl`, registered in
  `crates/engine-render/src/shader_lib.rs` and listed in the "Snippet library" table of
  `docs/ai/SHADERS.md` (decision 0751). It starts with `// snippet: <name>`, `// cost: ...` and
  `// use: ...` lines; every top-level name in it starts with `<name>_`; it has no bindings
  and no `var<private>`. A test checks all of this.
- Write from the technique, never from the file. Shadertoy shaders (CC BY-NC-SA by default),
  The Book of Shaders and LYGIA are not licensed for this repository: read them for ideas
  only. Lines may be copied only from MIT, Apache-2.0 or CC0 files, each with a row in
  `docs/ai/ASSETS-AND-LICENSES.md`.
- Every snippet states its cost per pixel, avoids unbounded loops and has a test that
  compiles it; a look snippet also has a reference image.

## REN-11 Baked light for still scenes

- Status (REN-11): done 2026-12-14, PR 455, level usable, OWN-1 pending
- Proof (REN-11): lavapipe (cloud, 4 cores): `engine-render --test baked_light` (ball in a room
  lit through a door turns red from the floor: refs `baked-light-far`, `-near`, `-none`; bake
  same bytes twice, `NotBaked` ball outside it; missing bake draws as before; fifth
  reflection probe used), `engine-cli --test light_bake`, `--lib light_grid`. Bake 147
  probes x 2 bounces 2.5 s. 1080p MSAA 4 frame, grid on every pixel: 74 to 90 ms (+16).
- Unchecked (REN-11): hardware GPU cost and bake bytes (OWN-1); headset; game shaders and
  snippets do not read the grid unless they call `grid_light`; light leaks through thin walls.
- Tier: Opus. Size: L. Wave: 3.
- Needs: REN-1.
- Decisions: 0398, 0399, 0400.
- Touches: `crates/engine-render/src/probes.rs`, a new bake operation.

**Build.** A grid of light probes (`LightProbes { extent, spacing }`) baked by an operation
(`light_bake`, deterministic, off the tick) so moving objects are lit by bounced light in a
static scene; more than four reflection probes, blended by distance. Light maps for static
meshes need a second UV set made by the engine: write that as an open question, not code.

**Done when.** A room lit only through a door shows colour bleed on a moving ball in
reference images; bake output is the same bytes twice; cost per frame recorded.

**Open question (REN-11): light maps.** Light maps (per-texel light on still meshes) need a
second UV set where no two triangles overlap and texels are spread evenly. glTF models may
bring one (`TEXCOORD_1`), built-in shapes and generated models do not. Choices: (1) an
engine unwrapper at import (chart by normal, pack with a skyline packer; a few hundred
lines, deterministic, adds a vertex attribute to every model that is baked); (2) take
`TEXCOORD_1` only and refuse models without it (no work, but most models have none);
(3) stay with probes and add a finer grid per room. Measured need first: a scene whose
still walls look wrong with the grid alone.

## REN-17 Shader snippets and `// @include`

- Status (REN-17): done 2026-12-13, PR 451, level usable
- Proof (REN-17): cloud Linux, debug: `cargo test -p engine-render --lib shader_lib` (rules,
  order, loops, stamps, error lines; every snippet validated by naga in a surface and a post
  shader); lavapipe `--test game_shader` included_snippets_draw_like_pasted_code (same
  pixels as pasted, stored snippet change rebuilds, error names `game:tint` line 2). First
  snippet `color`. No look change, no cost without includes.
- Unchecked (REN-17): hardware GPUs (no new GPU work); `.wgsl` snippet reload tried only
  through the code path, not a watched folder; sky shader includes by code review and the
  shared resolver.
- Tier: Opus. Size: M. Wave: 3.
- Needs: REN-15.
- Decision numbers: 0751.
- Touches: `crates/engine-render/src/renderer/game_shader.rs`, `effects.rs` (post shaders),
  `renderer/sky_dome.rs`, a new `shader_lib.rs`, `docs/ai/SHADERS.md`.

**Today.** A game shader is one WGSL source. Two shaders that both want a toon ramp or a
hash each carry their own copy, and an agent writes the same 60 lines again each time.

**Build.** An option line `// @include <name>` in a game, post or sky shader pastes a named
snippet once, before the game's own source, so the game's line numbers do not move. Names are
looked up in the engine's library, then (`game:<name>`) in `GameShaders`. A snippet may include
another; each is pasted once; a loop or an unknown name is a `render.shader` diagnostic. A
compile error inside a snippet names the snippet and its line. One-page index in SHADERS.md.

**Done when.** A test composes every library snippet into a surface shader and validates it;
the prefix and header rules are checked; a scene drawn with an included snippet matches the
same code pasted by hand, pixel for pixel; a shader without `// @include` composes to the same
text as before.

## REN-18 Noise and shape snippets

- Status (REN-18): done 2026-12-14, PR 452, level usable
- Proof (REN-18): `tests/noise_sdf.rs` (6 compute tests on lavapipe with `SPROUTYARD_REQUIRE_GPU=1`: hashes bit for bit against the CPU, value noise equals the cell hash on the lattice, gradient zero on the lattice and within -1..1, cellular F1/F2 against a CPU search, fractal ranges and octave clamp, 36 SDF and combine values); `shader_lib` unit tests compile both in a surface shader.
- Unchecked (REN-18): hardware cost (op counts are in the snippet headers, not measured); no reference image, the snippets draw nothing alone (REN-19 uses them); simplex noise left out.
- Tier: Sonnet. Size: S. Wave: 3.
- Needs: REN-17 for `// @include` (the snippet files can be written beside it).
- Decision numbers: 0750.
- Touches: `crates/engine-render/src/shaders/lib/`.

**Build.** Snippets `noise` (hashes, value, gradient, cell noise, capped fbm, domain warp) and
`sdf` (2D and 3D shapes, smooth union, subtraction, rounding), written fresh or from MIT
sources with notice.

**Done when.** Each function is checked against numbers worked out on the CPU, and each
snippet compiles alone and together with the others.

## REN-19 Stylised surfaces

- Status (REN-19): done 2026-12-13, PR 453, level usable, OWN-1 pending
- Proof (REN-19): cloud Linux, lavapipe: `--test stylised_surfaces` (references
  stylised-toon, -toon-flat, -rim-outline, -flash, -dissolve, -matcap, -gradient, -all;
  detail keeps the bumps, flash 0 equals plain toon, dissolve 1 equals an empty scene);
  every snippet validated by naga in `--lib shader_lib`. Release, 1080p, ball filling the
  frame vs 58.9 ms standard: toon +1.0, rim -0.3, outline +9.4, flash +3.0, dissolve +3.7,
  matcap -1.6, gradient +3.1 ms.
- Unchecked (REN-19): hardware cost and look (OWN-1); skinned and stereo draws with the
  snippets; dissolve with REN-18's noise.
- Tier: Sonnet. Size: M. Wave: 3.
- Needs: REN-17. REN-18 for the dissolve's noise (until then it reads a texture).
- Decision numbers: 0752.
- Touches: `crates/engine-render/src/shaders/lib/`, `examples/shaders/`.

**Build.** Look snippets for toonish but detailed surfaces: banded light that keeps normal
maps and texture detail (not flat cel), rim light, hit flash, inverted-hull outline, dissolve
with a glowing edge, matcap and gradient map. Each reads the scene's lights only through the
functions SHADERS.md lists, so shadows, local lights, fog and tone mapping still apply.

**Done when.** One reference image per look and one of them together; cost per look in
milliseconds at 1920 by 1080 on the software renderer (`OWN-1 pending`); a scene without them
draws the same pixels.

## REN-21 See-through glass in one pass for both eyes

- Status (REN-21): open
- Tier: Opus. Size: M. Wave: 3.
- Needs: decision 0872 (both eyes' depth copy in one-pass stereo).
- Decision numbers: 0873.
- Touches: `crates/engine-render/src/renderer/see_through.rs`,
  `crates/engine-render/src/renderer/stereo.rs`, `crates/engine-render/src/shaders/see_through.wgsl`.

**Why.** A headset frame with see-through models that read the scene (glass, water from REN-9)
or crossing panes draws a pass per eye: every opaque draw recorded twice and its geometry run
twice. Game shaders that read the depth and soft particles already keep one pass (0872).

**Build.** The three multiview passes of 0872 with a two-layer colour copy as well: the
opaque half resolves into a two-layer copy (or draws into it and draws back when single
sampled), the see-through and crossing pipelines get stereo forms that read their eye's
layer, and the crossing blend runs multiview into two-layer images.

**Done when.** The materials and see-through examples draw both eyes in one pass with the
copies (`views` 1) and match the passes per eye within 2 levels, at 4 and 1 samples; GPU time
of one pass against a pass per eye on the owner's PC (`OWN-1 pending`).
