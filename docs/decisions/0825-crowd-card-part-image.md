# 0825: Which part a card texel shows

Status: accepted (ANI-12).

## Problem

Far copies are image cards from an atlas drawn once per bake (decision 0469). A copy's second
colour (decision 0824) must show on its cards too, only on the parts its crowd names, and
which parts those are is the crowd's choice, not the bake's.

## Decision

- Every card atlas also records, per texel, the part drawn there plus one (0 empty), one byte
  a texel, for every bake: the atlas is drawn once, and drawing it again when a crowd first
  asks would make the first frame with looks slower than the rest.
- It is drawn as a third target (`R8Uint`) of the atlas pass, then copied into one storage
  buffer holding the level sheet's rows and then the high sheet's, rows padded to 256 bytes;
  the image itself is dropped. A buffer, not an image, because the card pipeline already
  binds the device's limit of 16 sampled images in the fragment stage.
- The card reads the part under its nearer frame's texel and applies the copy's second colour
  when the part's bit is in lane 2 of the look block, which carries the crowd's second parts
  for cards. Parts past the first 32 never take it. The card keeps the fade with the same
  screen pattern as the meshes. Patches and hidden parts stay on meshes: a card shows the bake
  as drawn.

Rejected: a part number in an existing image (every channel is used, and filtered values
would blend part numbers); one atlas per crowd (memory grows with crowds); a sampled image
(over the limit).

## Cost

One byte per atlas texel plus row padding: about 2 MB for the knight bake beside its 15.7 MB
atlas. A storage read per card pixel only on cards whose crowd names second parts.
