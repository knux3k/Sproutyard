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
