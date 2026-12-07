# 0466: Drawing crowds from a pose image: three levels and the hand-over

Date: 2026-12-07. Status: accepted. Package ANI-8.

## Context

With a bake (decision 0465) the CPU no longer needs to animate copies, but it still has to
tell the GPU where each copy is, what it plays and how detailed to draw it, and a game has to
turn a copy into a full character when one comes close or is picked, without a visible jump.

## Decision

- Component `CrowdDraw { bake, near, mid, far, shadows, copies }` (in `engine-core`,
  registered by the animation module) names a bake and the level edges in metres from the
  camera. A `CrowdCopy` is flat data: position, yaw, scale, clip number, phase (share of the
  clip at time zero), speed, tint, and a second clip with its weight. A scene lists a few;
  game code and crowd modules (NAV-5) add many through `CrowdDrawHooks`, called each frame
  with the same context as bulk draws and returning copies for an entity by scene id.
- Presentation only: copies are drawn at presentation time (`FrameData::time_f64`) and never
  enter the state hash; no system reads them. A copy's clip time is computed in `f64`, so it
  keeps its place after hours.
- The renderer (`renderer/crowd.rs`, `shaders/crowd.wgsl` appended to the PBR shader) uploads
  each bake's image once as a storage buffer. Per frame it sorts copies into levels by
  distance from the first camera and writes one 52-byte instance per copy: position and
  scale, yaw, the four pose image slots it reads (two frames of each of two clips), the blend
  weights and an 8-bit tint. The vertex stage turns yaw into the transform, so the CPU does no
  trigonometry, and clip clocks are worked out once per clip and frame, so a copy at normal
  speed needs no division. Every mesh part draws the same instances; what differs per part (material
  and its first slot: its skin's first joint or its rigid node) is a 48-byte uniform read at a
  dynamic offset. A first version wrote one instance per copy and part: 15 parts made 17 MB a
  frame for 10,000 knights and 6.5 ms of render CPU; a 96-byte instance with the transform rows
  1.0 to 1.3 ms; this layout 0.78 ms on 4 cloud cores with the software renderer. One instanced draw per part and level.
  The vertex stage blends the joint rows between frames, then between clips, and skins the
  vertex. The CPU skins nothing.
- Levels: near copies blend both clips on the full mesh; mid copies play whichever clip weighs
  more on the mid mesh; far copies do the same on the far mesh; past `far` (when not 0) they
  are not drawn. Near and mid copies cast shadows when `shadows` is set.
- The package text asked for far copies as a flat card. A mesh squeezed flat toward the camera
  saves nothing (it has the far mesh's triangles) and its parts fight in depth at distance,
  so far copies draw the far mesh as it is. A real image card (two triangles from an atlas of
  pre-drawn frames and directions) needs a render step of its own and moved to package
  ANI-10.
- The blend between two clips is linear in the model's space. The animation module blends
  each joint's own rotation, so the two part along chains: 17 cm at the sword tip at 40 % walk
  into run, against 1.8 cm for one clip.
- Hand-over: `engine_anim::crowd::swap_layers(bake, copy, seconds)` gives the `Animator`
  layers that continue a copy (its clips at the times it shows, its speed, looping). Spawn
  the character with them on the frame the copy leaves its list. Settle a blending copy to one
  clip first (fade its `blend` to 0 or 1 over a few frames): then the jump is the bake's frame
  step, under 2 cm on the knight (`crates/engine-anim/tests/crowd.rs`).
- Without a `CrowdDraw` nothing changes: no pipeline is built, no buffer made, no pass bound.

## Consequences

- Four focuses: modularity (opt-in component and hook; one call in the opaque pass and one in
  the shadow pass), context (copies are flat numbers), performance (10,000 copies cost about
  1 ms of render CPU for both eyes, `crowd_draw_budgets`), graphics (blended near copies,
  shadows, tints).
- Copies are opaque: a tint's alpha is ignored. They are not in the ray-traced scene, use the
  standard lights group in ray-traced frames, and are not drawn in the depth prepass.
- Distance is measured from the first camera; a second camera sees the same levels.
- Bake files are not hot-reloaded yet: a new bake shows once the scene reloads.

## Tool listing

`anim_bake_crowd` lists 2,443 bytes. The full tool listing (`all`, measured with
`--all-features`) stood at 402,938 on main before it and 405,381 with it, over the 403,000 limit
of `crates/engine-agent/tests/output_budget.rs`. The limit goes to 406,000. Folding the bake into
an existing operation would save little (its inputs are the bulk) and the package names the
operation, so the bytes are paid where agents need them.
