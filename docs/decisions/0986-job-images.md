# 0986: Job arrays shown as pictures

Status: accepted. On decisions 0596 (data images) and the job arrays of `engine_core::jobdata`.
Focuses 1 (modularity) and 3 (performance).

## Problem

A job that simulates a grid had no way to show it without Rust code: `JobDraw` draws one model a
cell, and `GameImages` is only reached from a game's own module, which a page's prebuilt web
module cannot hold.

## Decision

A component, `JobImages`, on the entity that holds the `JobData`: a list of pictures, each a name,
an array, where it starts, a size. They appear as `game:<name>` wherever an image name goes. An
`I32` array holds a packed 8-bit colour an element; an `F32` array holds 1, 2 or 4 numbers a pixel
as a data image. One array may hold several pictures.

They are built when a frame is extracted, so a headless run pays nothing. The version comes from
the ticks the two components last changed, so a still picture is not sent again, with the world's
id in it, for the reason of 0984. The bytes are a copy, because the frame outlives the tick.

A picture that does not fit is left out, and the shader or image that names it reports it. That
means the first frame needs one tick before it when a script makes the arrays.

Refused: a script call that sends pixels (each would cross into the script and back), and writing
into `GameImages` from a system (state that a headless run would then pay for).

## Checked

`arrays_are_shown_as_images` (engine-core), and pictures of `games/fluid-lab`.
