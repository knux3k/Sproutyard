# 0994: A game shader can say it makes the whole material

Date: 2026-12-30. Status: accepted.

## Problem

`lit_pixel` works out the standard material before it calls a game's `surface`: it reads the
base colour, metallic/roughness, glow and normal images and starts `Surface` from them. A shader
that lights itself writes every value over that. A driver may drop some of the reads, but not
all: the debug views and specular anti-aliasing use how the normal image changes from pixel to
pixel, behind a flag the compiler cannot see through.

The alpha cutoff costs more. Every opaque draw holds `if (base.a < cutoff) { discard; }`, also
where the cutoff is 0. A shader that may discard cannot settle its depth before it runs, so
pixels hidden behind nearer things are shaded in full.

## Decision

- The option line `// @own_material` says that `surface` makes the material. `Surface` starts
  from the instance's numbers: `Material`, `Tint` and vertex colour, metallic, roughness, the
  glow of the instance, the geometric normal. The glTF unlit mark still starts `unlit` at 1.
- None of the material's images are read, its glow factor included (it is meant for its image),
  and its cutoff cuts nothing: not in the picture, not under `AntiAliasing.cutouts`, not in the
  shadow of a `// @cut_shadows` shader. A `discard` in `surface` cuts everywhere it did.
- It is a constant in the composed source (`GAME_OWN_MATERIAL`), so there are no more pipelines;
  such a shader makes no coverage form, so a scene with `cutouts` makes fewer.
- The line without a `surface` function is an error. Shaders without the line draw as before.

Rejected:

- Taking the cutoff test out of every game shader on an uncut material. A shader may set the
  alpha below zero to hide a pixel, which works today, so pictures could change unasked.
- Skipping the images when `unlit` ends at 1. That is known only after `surface` ran, pixel by
  pixel, and it may have used what it started from.
- Also building the engine's own solid materials without the alpha test, as pipelines of their own.
  It was built and timed: no gain on the software adapter, and the main colour pass took the same
  time on the card in both views below.

## Result

On Linux's software adapter at 1920 x 1080 with 4 samples, 24 screen-filling planes painted by a
shader that sets every value (`cost_of_an_own_material`, by hand):

| Planes | Without | With |
|---|---|---|
| farthest first, every one shows for a while | 304 ms | 264 ms |
| nearest first, 23 of 24 hidden | 303 ms | 135 ms |

Runs differ by up to a fifth on this machine. With the line but the alpha test kept, the gain is
gone in both rows (316 and 258 ms or worse), so leaving out the images alone is not enough here.

On a desktop graphics card, one 2480 x 2480 view, medians of three rounds, against the build
without this change:

| View | Main colour pass | Wait for the GPU | Whole frame |
|---|---|---|---|
| wide, several hundred draws | 10% less | 9% less | 4% less |
| close, few draws | 24% less | 17% less | 14% less |

Adding the line to a shader that calls `discard` as well changed nothing measurable. Where the
processor sets the pace, the frame takes as long as before.

The pictures are the same to the byte with and without the line for a shader that sets every
value, lit and unlit, on a model with images, and for leaves cut by `discard`, with their shadow.

## Limits

- A shader that calls `discard` keeps the late depth; only the image reads go.
- On a cut-out model the shader must cut the holes itself.

## The four focuses

Modularity: a game's own look pays only for itself. Context: one word, one table row.
Performance: above. Graphics: nothing changes for shaders without the line.
