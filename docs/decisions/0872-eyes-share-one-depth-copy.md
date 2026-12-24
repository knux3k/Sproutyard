# 0872: Both eyes read one two-layer depth copy, so one-pass stereo stays one pass

Date: 2026-12-24. Status: accepted. On decisions 0285 and 0710 (one-pass stereo) and 0870
(game shaders read the scene's depth). Focuses 3 (performance), 4 (graphics).

## Problem

A frame that draws a game shader with `// @scene_depth` splits its world pass to draw a depth
copy (0870). One-pass stereo drew nothing that splits, so a headset frame with such a shader
in view fell back to a pass per eye: every opaque draw recorded twice and its geometry run
twice, on every frame of a game whose water is nearly always in view.

## Decision

When only such game shaders and soft particles split the frame (no surface reads the
colour, no crossing blend) and the device draws both eyes in one pass, the frame stays one
pass for both eyes, split in three multiview passes: the opaque half (samples and depth kept),
both eyes' depth copy into a two-layer single-sample `Depth32Float` array with multiview depth
pipelines, then the see-through half, which resolves. Each such shader's stereo form binds
the copy as `texture_depth_2d_array` and reads the layer of the eye it draws
(`game_eye`, set with the eye's view at every entry point); its group 3 is made each frame
over the array, as the per-view groups of 0870 are. Frames with anything else that reads the
copies still draw a pass per eye.

## Checks

`each_eye_reads_its_own_depth` (engine-render `tests/game_shader_scene_depth.rs`, drawn): at 4
and 1 samples, a frame that asks for one pass draws one pass (`views` 1) with the fade on, its
eye's picture is within 2 levels of the passes per eye, and the sheet fades. The other drawn
stereo, particle and game shader tests pass. GPU time of the three passes against one is for
the owner's PC.

## Soft particles

Soft particles read only the depth, so they read the same copy: their stereo soft pipelines
bind it as `texture_depth_2d_array` (group 3) and read their eye's layer. A frame whose only
readers of the copies are such game shaders and soft particles keeps one pass. Test
`soft_particles_keep_one_pass_for_both_eyes` (engine-render `tests/particles.rs`): at 4 and 1
samples the one pass matches the passes per eye within 2 levels and the cloud fades.

## Not done

See-through glass and crossing panes still take a pass per eye: they also read the colour,
which needs a two-layer colour copy and its draw-back. Planned as REN-21
(`roadmap/rendering-2.md`, decision number 0873).
