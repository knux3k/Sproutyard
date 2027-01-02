# 0838: Crowd copies step their own legs from a closed form

Status: accepted (ANI-16). Differs from the package's plan, which baked 45 bands of cycles.

## Problem

`AnimGait` (0836) plants the feet of a full character of any stance and leg length, but keeps
state per foot and runs on the CPU: 5,000 copies would cost far more than a frame. A crowd
copy plays clips, and a clip fits one leg length at one pace.

## Decision

- The compute pass that shapes each near and middle copy's bones (0831) also steps its legs.
  A copy carries four numbers: how far into its stride it is, how long the stride is, how much
  it turns in one, and its Froude number (pace against leg length). The gait of 0836 (duty,
  footfall, lift, crouch by Froude number) then gives every foot's place, two-bone reach gives
  the joints. Nothing is kept per foot on the GPU, and no image is added.
- Why not baked bands: five stances by three leg lengths by three ratios is 45 sets of cycles,
  about 11 MB for a 51-node body (calculated from 247 KB a set), and blending two bands puts a
  foot between two places, which slides. Reach from the copy's own bones fits every length.
- A bake lists its legs (`anim_bake_crowd` with `gait`, the fields of `AnimGait`, and an
  optional knee side each, `bend`; the default is the side at rest). They are a section of the
  file after the body; a file without it reads as before.
- Far cards and copies without a body play short cycles baked at chosen stances
  (`gait.stand@S`, `gait.walk@S`, `gait.run@S`), at the same point of the stride as the near
  copy. Any clip named `name@0` and `name@1` is blended by the copy's stance and played by its
  plain name; numbers in such a list are those the operation prints.
- It is asked for: `CrowdGait` beside the `CrowdDraw`. A navigation crowd whose bake lists legs
  then keeps a stride per row, moved on by the ground the row covered. Everything else, and a
  row that holds a pose (0953), draws as before. Game code sets `CrowdCopy.walk`, with
  `engine_core::gait::GaitClock` to keep the stride and `CrowdGaits` for the leg lengths.
- Meanings: a copy's `position` is the ground under the body; its `scale` counts in leg length
  and stride; `ground` is the way the ground faces (zero: flat), as a plane; `arms` how much
  the front legs follow the clip, by crowd (`CrowdGait.arms`, only as far as they carry
  nothing) or by row (`set_row_walk`). The pose depends only on these, so a copy can be drawn
  at any moment in any order. A jump faster than legs go counts as no ground covered.
- Strides and row settings are presentation: not hashed, not saved.
- An upright body stands at 80 degrees (0836) or, new here and in `AnimGait`, as straight as its
  clip does if that is straighter. So the arms of a clip stay where the clip has them beside the
  body, and only go up and down with the hips.
- `engine_anim::crowd::copy_bone` gives where any bone of a drawn copy is in the world, from the
  numbers the near copy is drawn with, for a tool or a hat a game draws itself. It poses one
  skeleton on the CPU a call.
- `AnimGait` shares the gait table, which moved to `engine_core::gait`. Its knees could bend
  the wrong way when a leg was straight; they now bend as at rest, or, where the rest leg is
  straight, back legs forward and front legs back.

## Measured and not

- Feet (test, legs 0.3 to 1.2 m, stances 0 to 1, level and sloped ground): at a steady pace a
  planted foot moves at most 0.35 mm a tick; `AnimGait` moves it 0.
- While the pace or gait changes planted feet slide, since no copy remembers where its foot was.
  Worst run (stand to run to stand, 0.6 m legs): upright 1.2 cm a tick, on all fours 2.6 cm, for
  about 20 ticks around each change between walk, trot and run, most in a hard stop; one foot
  slid 7 cm in one step upright and 23 cm on all fours, where the pairs change their order.
- Tried against it: easing the pace half as fast (upright 1.0 cm a tick, all fours 2.5 cm, for
  longer) and letting the cycle make up for the stride's change (0.9 and 3.0 cm). Neither is
  worth it. A copy whose feet are looked at closely becomes a full character (ANI-17).
- A hand that follows the clip (the knight, walking at 0.86 m/s): it goes up and down by 2 mm
  about its standing place, and not sideways or forward. Standing, it is 9 mm above the clip's
  place, which is the height the walk stands at; a body with other leg lengths stands higher or
  lower by the difference.
- CPU, 500 rows, release, cloud container: tick 1.45 to 1.72 ms, frame extract 0.29 to 0.35
  ms. 5,000 rows: tick 4.5 to 4.7 ms, extract 1.0 to 1.3 ms. Measured.
- Rows step on all cores from 1,024 rows on, each row's clock depending on itself alone. 5,000
  rows, 4 cloud cores, four runs each: a tick is 4.72 ms on one thread and 4.19 ms on all, 3.73
  ms without stepping; same state hash.
- GPU, RTX 2080, Vulkan, `bench --headset` (2160x2160 an eye), two runs each: the shaping pass
  takes 0.36 ms with stepping and 0.27 without for the 500 of the example (a frame 7.1 and 6.8
  ms), 0.52 and 0.40 ms for 5,000 near and middle copies (`mid` 1000, 16 million triangles, 41
  and 39 ms a frame: a worst case for the pass, not a scene to build). On that PC's processor, 5,000
  rows on one thread cost 1.0 ms a tick and 0.5 ms a frame more with stepping. No shadows drawn.
- Memory: 96 bytes a copy for the pass (48 before), 247 KB a baked stance for 51 nodes.

## Left out

- Legs a body lacks (a leg mask): with ANI-17, which brings bodies without limbs up close.
- Steps and stairs under one copy: a plane only.
- Three pairs of legs are footed by pair as in 0836, without a footfall of their own.
