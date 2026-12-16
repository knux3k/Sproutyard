# 0757: Pad button pictures in text

Date: 2026-12-16. Status: accepted (INP-1 pad glyphs part, KIT-16 pad pictures part). Focuses 1
(modularity), 2 (limited context), 4 (graphics). The number was the first free one when the
work began (0753 was the last on main); the input area's block is used up.

## Context

`{bind:jump}` draws the current binding as text, and for a pad it is a name such as `A` or `LB`.
AST-10 put CC0 prompt pictures in the asset pool, but nothing drew them. Text is drawn from one
distance-field atlas (decision 0520); the prompts are small coloured PNGs.

## Options

1. A second image pass that places pictures between text runs. A new pipeline and layout
   rules, and wrapping and clipping would need to know about it.
2. Pictures as glyphs of a face in the existing atlas: one more kind of font in the list.
3. A symbol font made from the pictures. A tool step for every pack, and a binary file that
   cannot be checked by eye.

## Decision

Option 2.

- A font name ending `.prompts.json` is a prompt set (`sproutyard.prompts`, version 1): `pad`
  maps button names to PNG files beside it. `Fonts` loads it as a face: each picture is scaled
  to 0.9 em tall, made into a distance field and filed under a private-use character,
  `U+E000` plus the button's place in `engine_assets::prompts::PAD_PROMPTS` (18 names: the
  buttons, `LeftStick`, `RightStick`). Line wrapping, clipping, alignment, outline and shadow
  work on it as on any glyph. A button without a picture is a box, as any missing character.
- The picture is the PNG's alpha, so it takes the text colour. The outline art of a prompt pack
  (a ring with the letter as a gap) works; the filled coloured art loses its letter.
- The input host writes those characters into `BindingLabels` for pad bindings only when
  `UiFontDefault` or `UiFontsReady` names a prompt set, and the device used last is a pad.
  Keyboard labels and games without a set keep their text. `labels_with`, `label_with` and
  `input_label_with` take the choice; `labels` and `label` keep their meaning. The list of
  names exists twice (assets cannot see input); a test holds them equal.
- Text that must be shaped (Arabic, Thai, ...) takes the other layout path, where a picture
  character is a box. The characters U+E000 to U+E0FF are left out of the shaping test so
  plain Latin text with a picture does not take it.

## Rejected

Colour pictures: a second atlas and pipeline for four buttons. Pictures in world canvases:
those texts are not drawn by this pass; they keep the text label.

## Consequences

Nothing in the state hash or any reference image changes. A pack's manifest is a few lines of
JSON; writing one for the Kenney packs in the pool is a follow-up in the assets repository.
