# Hand gestures: press, stroke, scoop, clap and more, from any device

Add `HandGestures` to a `Hand` (page `hands.md`) and it reports what the hand is doing,
worked out from recorded input only, so runs replay to their hash. What a gesture does is
the game's.

## First set

press (detail `depth`), stroke (`path`, `length`), poke (`speed`), pinch, scoop (`volume`
in litres), draw (`points`, `surface`), strike (`direction`, `speed`), fan (`direction`,
`speed`); two hands: clap, cup (`seconds`), wring (`angle`), pull_apart (`distance`).

## Scene

- `HandGestures { pair, push, cup, air, both }`: `pair` is the other hand's id, for the
  two-hand gestures (set it on either hand). The four actions are for a pointer or a pad;
  a tracked hand makes everything by moving.
- Shape comes from grip and trigger on every device: open, cup (grip in the touch band),
  point (grip held), pinch (trigger), fist (both).
- How a pointer or pad makes each (bind the actions in the action map, rebindable):
  press = push over a surface; stroke = push and move; poke = grip, quick push; pinch =
  trigger; scoop = cup, push into ground or fluid, move; draw = grip and air, move;
  strike = grip, trigger and air, flick; fan = air, sweep; clap = both, flick left; cup =
  both and cup, left until together, hold; wring = both and a fist, close, then up or
  down; pull_apart = both and grip on one thing, right.
- A game's own gestures: resource `GestureTemplates { templates: [{ name, hands (1 or 2),
  shape ("point", "" any), band ("hold", "" any), path ([[x, y, z], ...] in the viewer's
  frame, x right, y up), tolerance (per mille, 0 = 150) }] }`. A matched template wins
  over the first set's reading of the same motion.

## Read it

- `onMessage` kind "hand_gesture" on the hand's script (and on what it was on), detail
  `name`, `stage` ("begin", "more", "done"; act on "done"), `strength` 0..1, `kind`,
  `point`, plus the gesture's own fields. Tests see engine events "hand_gesture".
- `HandGestureState` on the hand: `band` (open, touch, hold, squeeze, crush, with a
  margin before falling back), `shape`, `recent` (latest gestures).
- `hand_state` lists each hand's band and latest gestures.
- Every stage is a feedback pulse: a headset plays it as haptics.

## Test headless

One `input_script` step per gesture: `{"tick": 20, "hand": 10, "gesture": "press",
"aim": [x, y, z]}`, optional `toward` (direction, default the viewer's right), `normal`
(surface, default up), `size` (templates). The steps take 120 ticks: leave 150 between
gestures. A tracked two-hand gesture moves the `pair` hand too; a pointer or pad uses
`both`. Raw steps take `push`, `cup`, `air`, `both` and `roll` (radians about x).
Bare tracked hands (finger joints) are not read yet.
