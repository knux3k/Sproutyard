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

## Update, 2026-12-16: Tripo rigs

The pending rig step of AST-9. Tripo's `rigging` is now true. A rigged request runs two jobs
on the finished model's task id, through the same task endpoint and status polling:
`animate_prerigcheck` (its `output.riggable` must be true) and then `animate_rig` with
`out_format: "glb"` and `spec: "mixamo"`, whose `output.model` is downloaded.

- Mixamo names, not Tripo's own: the humanoid roles (`engine_anim::humanoid`), the mock's
  rigged figure and the clip library already read them, so the clips step works unchanged.
- The pre-rig check is asked first because it costs nothing and gives a reason; a rig job on a
  model that cannot be rigged fails without one, or bills for a broken skeleton. A refused
  model is not written. The model job before it was billed by the service but is not in the
  spend ledger (the ledger records only finished outputs, as for every other failed call).
- Price: `PRICE_PER_RIG` 0.25 USD on top of the model's 0.40, an upper guess from the
  documented example answer (25 credits). UNVERIFIED like the rest of the plug-in (decision
  0019): field names are from the service's v2 documentation and client libraries, and no
  live call was made.
- `generate.rig_unsupported` stays for any 3D provider that cannot rig.
