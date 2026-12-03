# 0709: 64 frame values for game shaders

Date: 2026-12-03. Status: accepted. Extends 0706.

## Context

`GameShaderFrame` held 16 four-number values (decision 0706). A game's style layer filled 14
of them with its lighting values, and the next need was a short list a ground shader loops
over each frame: up to 32 points (centre and radius) round which the ground is drawn
differently. Neither the 2 free values nor a material's 16 numbers can hold it, and a
material's images are files, not data set each frame.

## Decision

- `MAX_FRAME_VALUES` goes from 16 to 64 (1 KiB): the WGSL `GameFrameU` array follows it, and a
  unit test checks the two agree.
- `GameShaderFrame::default()` is written by hand (arrays over 32 have no derived `Default`),
  and `FrameData::game_frame` becomes an `Option`: `None` when the game sets nothing, drawn as
  all zero, as before.
- The buffer is still one per renderer, written only when the values change.

## Cost

A uniform buffer of 1 KiB instead of 256 bytes, written only on change. Well under the
16 KiB minimum uniform size every backend supports.
