# 0555: More recipe kinds and a project style line

Date: 2026-12-06. Status: accepted. Focuses 2 (tokens), 3 (performance), 4 (graphics).
Roadmap package AST-9.

## Context

Recipes made images, textures and models. A scene also needs a sky for `Environment`, a
material with normal and roughness maps, colliders and, for animation, rigged models; and
every prompt repeated the project's look by hand.

## Decision

- `environment`: a 2:1 image (default 2048 x 1024), left and right edges blended over a band
  of 1/16 of the width so the seam meets. Integer arithmetic like the rest of post-processing.
- `texture_set`: one provider call; the colour is made tileable, and a normal map (Sobel
  slopes of brightness, wrapping, glTF green-up) and a metallic-roughness map (roughness 0.55
  to 0.94 from brightness, no metal) are worked out from it. Paying for three images would
  cost three times and they would not line up. Extra files are listed in the provenance
  record and checked when deciding whether the recipe is up to date.
- `model.collider` (decision 0554) instead of a separate collider recipe: the collider belongs
  to the model it was made from.
- Reduced-detail meshes are not a recipe step: the renderer already builds levels at half
  and a quarter of the triangles when a model loads (`LevelOfDetail`); a second copy on disk
  would only drift from it.
- `model.rig`: providers declare `rigging` in `ProviderInfo`; none can yet (the 3D provider's
  auto-rig is not built), so the recipe is refused with `generate.rig_unsupported` before any
  call. When one can, the rigged output feeds the animation packages.
- `style.txt` in the recipe folder: its first non-empty line (400 bytes at most) is appended
  as `<prompt>. <style>` to every recipe with a prompt, unless the recipe says
  `"style": false`. It is part of the prompt and so of the cache key: changing the style
  means new calls, never silently reused old pictures.
