# 0722: Stored game shaders are built when the store changes, not when first drawn

Status: accepted

## Problem

A game measured a 42 ms frame (against an 11 ms budget) at the same point of a scripted walk in
every run, and two smaller ones later. Each was the first frame that drew a game's own shader
(`ShaderMaterial`): `ensure_game_shader` compiled the module and its pipeline on first draw, and
the stereo, skinned-stereo and coverage forms on their first use. Pipeline warm-up (decision
0412) covered only the engine's own pipelines. In that game about half of the stored shaders were
first drawn after loading.

## Decision

- `warm_pipelines` builds every shader in the `GameShaders` store, with the forms the current
  targets need (stereo and skinned stereo when a stereo target exists, the coverage form when
  cut-outs use it), whenever the store or those targets change. The check is a pointer compare
  of the store's snapshot, so a frame where nothing changed costs nothing.
- Shaders stored before the first frame are therefore built inside warm-up. A shader stored
  during play is built in the frame it is stored, not the frame it is first drawn.
- A game-shader draw asks for the coverage pipeline only for a cut-out part; asking for it made
  it, so it was built for every part.
- Test `a_stored_game_shader_first_drawn_in_play_needs_no_new_pipeline` in `warm_up.rs`.

## Consequences

Loading takes the compile time of every stored shader, including ones a scene may never draw.
A game that stores many shaders it rarely uses should store them when they become needed.
