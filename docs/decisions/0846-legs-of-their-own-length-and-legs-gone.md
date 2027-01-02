# 0846: Pegs and missing legs

Status: accepted (ANI-17).

## Decision

- Each stepping leg is whole, a peg (1 to 99 percent of its length) or gone: `Body.legs` for a
  copy, `AnimGaitLegs` for a full character, `legs` of `body_set`, the fourth argument of
  `engine.bodySet`. Both follow one plan, `engine_assets::body_walk::plan`.
- The legs that are left share the stride evenly when one is gone. The body moves over them and
  leans half as much into turns. A short leg stays on the ground for less of the stride, and its
  pair for more (a limp). One leg left under an upright body hops.
- A peg meets the ground with its end, without an ankle. The bones past it go straight on: hide
  them with a part made for the peg, or with part byte 255.
- A body whose steps are spaced evenly does not bob: no moment of the stride leaves every hip
  free to rise, and with the bob three legs could not reach the ground (6.8 mm of slide).
- The compute pass works the plan out for copies. The package planned baked sets for the cases a
  bake asks for; 0838 left no bands to add to, and the plan needs none and no extra bytes.
- Not built: the peg with a stiff knee. Its knee bends as a short leg's does.

## Consequences

- Planted feet of full characters with pegs or legs gone do not slide (0.0000 m measured). Copies:
  at most 0.49 mm a tick at a steady pace, at most 2.9 cm a tick while speed, turn or gait change.
- The pass and its CPU twin agree within 8 mm on a model whose bones are up to 2 m long, in one
  case where a software driver's `asin` is coarse; whole legs agree within 1 mm.
