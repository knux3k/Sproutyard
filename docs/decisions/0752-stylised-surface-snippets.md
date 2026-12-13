# 0752: Stylised surfaces are library snippets, toonish but detailed

Date: 2026-12-13. Status: accepted. Focuses 4 (graphics), 2 (tokens), 1 (modularity),
3 (performance). Roadmap package REN-19.

## Context

Stylised games (toon light, rims, outlines, dissolves, matcaps, gradient maps) had to write
their own lighting in a game shader (decision 0706). With `// @include` (decision 0751) these
can be named instead. The owner asked on 2026-12-13 for a look that is "toonish" but still
detailed: not flat cel shading that throws away texture and normal-map detail.

## Options

1. Built-in materials (a `ToonMaterial` component, a `Material.style` field). Scene data and
   a new pipeline variant per style, and each tweak (bands, edge, rim width) a field.
2. Library snippets the game shader calls, with the tweaks as function arguments. The look
   stays in the game's few lines; nothing changes for scenes that do not use them.
3. Flat cel shading only (light quantised from the mapped normal). Simplest, but it either
   loses the normal map or makes it noisy inside the bands, which is the look the owner
   asked to avoid.

## Decision

Option 2, with these snippets: `toon`, `rim` (rim light and hit flash), `outline`
(inverted hull with `// @cull front`), `dissolve` (with its own small value noise, so it does
not wait for the noise snippets of REN-18), `matcap` and `gradient`.

- Toonish but detailed: `toon_surface(s, i, bands, soft, detail)` takes the bands from the
  smooth geometric normal and adds the mapped normal's bumps on top (`detail` 0 flat to 1
  full), keeps the texture's colour, and still counts shadows, the sky's light and point
  and spot lights (in the same bands), with a sharp highlight from roughness and metallic.
- Lights are read only through the functions SHADERS.md lists (decision 0706), so a change
  in how the engine stores lights does not break them.
- No derivative functions in the snippets (they would fail in shaders that call them from
  `vertex`) and no loops beyond the engine's own light loop.

Measured on the software renderer (lavapipe, release, 1920x1080, 4x MSAA, one ball filling
most of the frame; standard material 58.9 ms): toon +1.0 ms, toon with rim -0.3, with an
outline hull +9.4 (a second draw of the model), flash +3.0, dissolve +3.7, matcap -1.6,
gradient +3.1. Noise of a few milliseconds between runs; hardware numbers are owner check
OWN-1.

## Consequences

- Focus 4: a stylised look in three to eight lines, keeping texture and bump detail.
  Focus 2: one table row per snippet in SHADERS.md. Focus 1: a game can copy a snippet into
  its own `game:` snippet and change it. Focus 3: each costs about the standard material
  except the outline's second draw.
- An outline needs a second entity with the same model and the hull shader; a screen-space
  outline is a post effect (`examples/shaders/ink-outline.wgsl`).
