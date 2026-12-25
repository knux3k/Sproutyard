# 0824: Crowd copies that look like individuals

Status: accepted (ANI-12).

## Problem

Two copies of one crowd bake differ only in tint, scale and clip. A game wants each to look
like someone: a second colour on some parts (clothes), a fade (arriving, leaving, a ghost), a
patch (a badge, a stain) and parts taken off (a hat, a shield), for thousands of copies,
without a draw per copy and without the look touching the simulation.

## Decision

- `CrowdCopy` gains `second` (colour and strength in its alpha, default strength 0), `faded`
  (0 to 1, how much has faded away), `patch` (1 is the first patch, 0 none), `patch_place`,
  `hide` (a 32-bit mask) and `body` (reserved, 0). Every one is zero, or a no-op white, for
  today's copy, so copies built any way (scene files, hooks, `Default`) draw as before. They
  are reflect-ignored like `up`: set by hooks, not scene files.
- Optional component `CrowdLooks` beside a `CrowdDraw` says what the values mean for its
  model: the parts (glTF node names) the second colour takes, the part names of the hide bits
  (up to 32), a patch image (a strip of `patch_count` square patches) and up to 16 places (
  rectangles of the model's texture coordinates). Without it a copy draws only its fade. A
  name no part of the model's first 32 has is a warning that lists the parts.
- On the GPU the values ride in the copy's instance, which grows from 60 to 76 bytes: one
  `vec4<u32>` look block at vertex location 15 with fixed lanes. Lane 0 is the second colour
  as four 8-bit numbers; lane 1 the fade (bits 0 to 7), patch (8 to 15) and place (16 to 23),
  bits 24 to 31 free; lane 2 the parts hidden (meshes) or the parts the second colour takes
  (cards); lane 3 the body index (on mesh instances, since decision 0832, the copy's first
  body palette entry plus one; cards keep the body index). Later values take the free bits or a new block after this
  one, never a moved lane, so a game shader on crowds can read the block as it is.
- Part names become part bits once per change of the component or bake (`LooksMeaning`), and
  each copy's hide bits become part bits on the CPU, so the vertex stage tests one bit. A
  hidden part's vertices go outside the view (no triangle drawn); its draw still runs, which
  keeps the draw count. The second colour multiplies the part's base colour as the tint does;
  the patch is laid over the base colour in the surface hook where the place's rectangle is,
  by the patch's alpha. The fade drops a fixed screen pattern's share of pixels, the same
  pattern the mid level uses to give way to cards, so a fading mid copy and its card still
  cover each pixel once.
- A crowd with `CrowdLooks` has its own pose group (the bake's pose image and part uniforms,
  its patch image and a 272-byte looks uniform); others share the bake's group with a white
  texel. The same draws either way.
- Rows of an engine crowd get their look from `engine_nav::crowd::set_row_look`,
  `CrowdAccess::look`, the operation `crowd_look` and the script call
  `engine.crowdLook(crowd, row, look)`. Looks live in the crowd's runtime in a map by row and
  in its module save bytes after the own targets; never in `Crowd::state` or the state hash.
  A plain look removes the entry; freeing the row removes it.

Rejected: a storage buffer of looks indexed per copy (a second upload and an index in the
instance anyway); a draw per look group (the draw count grows with variety); scene-file
fields on `CrowdCopy` (the compatibility rules forbid new component fields there, and looks
change at run time).

## Cost

16 bytes more per drawn instance (CPU write and upload, GPU vertex fetch): 10,000 copies
upload 0.76 MB a frame instead of 0.6 MB. A row with a look costs 11 bytes plus its map
entry at run time and about a dozen bytes in a save; a row without costs nothing. Per crowd
with looks: one bind group, the 272-byte uniform and its patch image. In the shaders: a bit
test and a multiply per vertex, and one texture read per pixel only where a patch is set.
Render CPU for 10,000 copies, both eyes (`engine_budgets crowd_draw_budgets`, release, 4
shared cloud cores with lavapipe): the code before this change read 1.29 ms there, after it
1.36 to 1.58 ms without looks and 1.33 ms with every copy dressed, in the same run. Runs on
that machine vary by a quarter of a millisecond, so the looks themselves cost nothing
measurable; the rest is the larger instance and copy. That machine is over ANI-8's 1 ms budget
(0.78 ms when set) with or without this change; the budget is kept and GitHub's release run
judges it.

## Proof

`cargo test -p engine-cli --test animation -- look` (GPU): 1,000 copies with their own looks
in the same draws and instances as without, a reference image, the component with plain
copies giving the plain image; one copy's look near, mid and far against references, the card
with the look as close to the far mesh with it as without. `cargo test -p engine-nav --test
crowd_looks`: a row's look reaches its copy, stays out of the hash, survives a snapshot, bad
looks refused.
