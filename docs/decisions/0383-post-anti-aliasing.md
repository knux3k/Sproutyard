# 0383: One image pass for anti-aliasing without multisampling: FXAA

Date: 2026-12-06. Status: accepted. Focuses 4 (graphics), 3 (performance), 2 (context).
Roadmap package REN-2.

## Context

Windows and shots multisample 4 times by default, but the `low` quality preset, a headset
short on time and any host that opens a 1x target draw with stair-stepped edges and nothing
to soften them. Temporal methods need motion vectors, which the renderer does not have.

## Options

1. FXAA (luma edge search, one full-screen pass, one image read, no lookup tables).
2. SMAA 1x: sharper text and fewer blurred textures, but three passes (edges, blend weights,
   blend), two precomputed lookup images shipped with the engine, and a stencil or extra
   image between passes.
3. CMAA2: good quality, but compute shaders with atomics and several dispatches.

## Decision

Option 1, a FXAA 3.11 quality pass (12 search steps) written for this renderer in WGSL.
It is the one pass the package asks for, reads only the finished picture, works on every
wgpu backend and in each eye of a headset frame, and costs one texture read per tap. The
cost of SMAA's second and third passes buys little at the 1080p and headset sizes the
engine targets.

- When: only on frames drawn without multisampling (`AntiAliasing.post` is ignored under
  multisampling), so a scene can leave it on and every quality preset gets the right one:
  `high` multisamples, `low` (1x) runs the pass.
- Where: on the world picture only. The main pass draws the world into an image of the
  frame's size, the pass writes it into the target, and sprites, world panels and UI are
  drawn after it in a pass that keeps the depth, so text and pixel art stay sharp. Each eye
  of a headset frame gets its own pass (one-pass stereo steps aside, as with bloom), and
  with `RenderScale` the pass runs on the internal image before it is scaled.
- Luma from the square root of linear colour on sRGB targets, a pipeline constant.

## Consequences

- Measured on a test pattern (`tests/edges.rs`): hard edge steps of a turned black block
  fall 2.7 times, of a cut-out fence 2.2 times, against 1x without the pass.
- Text-like detail in the world (a sign's letters) softens a little; FXAA cannot tell it
  from an edge. Games that need crisp world text keep multisampling.
- Focuses: graphics (clean edges on the cheapest setting), performance (one pass, nothing
  when off or multisampled), context (one boolean an agent sets once).
