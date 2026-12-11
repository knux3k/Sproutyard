# 0609: Hand gestures from recorded hand input, one sample for every device

Date: 2026-12-11. Status: accepted. Roadmap package INP-7. Focuses: modularity (opt-in per
hand, a game's own gestures as data, matched by the engine's code), token use (one event
kind and one script step per gesture instead of a recogniser per device in every game),
performance (integer arithmetic on one sample per hand a tick, one short ray only while a
tracked hand moves outside a surface), graphics (none).

## Context

A hand points, grabs, holds and throws (decisions 0517, 0518). A game whose hands are its
main tool must also tell a press from a stroke and a scoop from a poke. Without engine
help it reads raw poses each tick and writes its own recognisers once per device, outside
what a recording guarantees.

## Decision

1. Opt-in component `HandGestures { pair, push, cup, air, both }` on a `Hand`. The module
   writes `HandGestureState` (hashed, saved simulation state) and, per stage of a gesture,
   the engine event `hand_gesture` (the script module already delivers every `hand_*`
   event as `onMessage`), a `HandGesture` in `HandGestureState::recent`, and a pulse
   `FeedbackKind::Gesture` in `HandFeedback` (the headset plays it as haptics).
2. Every tick, after the hands step and in the same system set, each hand becomes one
   integer `Sample`: millimetres, mm/s, per mille, mrad/s. Quantising floats that came from
   recorded input once and then using only integer arithmetic (an integer square root, no
   floats) makes every threshold an integer in the fixed step, the same on every platform.
   Speeds are mm per tick times the integer ticks per second.
3. The recognisers (`recognize.rs`) read only samples and the hand's state, never the world,
   so the same code serves every device and unit tests feed them hand-made samples:
   - contacts: press (open hand deeper than 10 mm, a pulse per 10 mm), stroke (an open hand
     travelling 60 mm along the surface), poke (a pointing hand in at 400 mm/s and out within
     15 ticks), scoop (a cupped hand through ground or fluid, volume = depth x travel x 80 mm);
   - pinch (the trigger with the grip open);
   - motions, a run of ticks faster than 150 mm/s ended by 3 still ticks or a change of
     shape: strike (a fist at 2 m/s), fan (an open hand through the air at 0.8 m/s average,
     250 mm, nearly straight), draw (a pointing hand over 100 mm; on a surface it must travel
     along it), and the game's templates;
   - pairs: clap (open hands from 120 mm to 50 mm within 12 ticks, each coming at 150 mm/s),
     cup (cupped hands within 70 mm, still for 10 ticks), wring (fists within 180 mm turned
     against each other about the line between them, 0.3 rad each, 1.2 rad apart), pull
     apart (both holding one thing, 100 mm further apart).
   A move faster than 20 m/s is a jump (a cursor or a scripted hand put somewhere) and ends
   the motion in progress without a gesture.
4. Shape and bands. `GripBand` (open, touch 150, hold 400, squeeze 700, crush 920 per
   mille, left only 50 below the entry) and the trigger give a `HandShape` (open, cup,
   point, pinch, fist) on every device. A controller's analog grip reaches every band; a
   mouse button cannot, so the `cup` action gives the touch band.
5. Devices. A tracked hand makes the gestures by moving: its sample is its position; it
   enters a surface by passing through it (a ray from the last position to this one) and
   stays in while it is behind that plane, so a palm pressing a table is seen whichever way
   the controller points. A pointer or pad hand moves a point across a plane facing the
   viewer, 3 m per view (so a pad's full stick, 0.75 views a second, reaches a strike's
   2 m/s and a mouse is not faster for being a mouse); `push` takes it into the surface
   under the cursor (up to 60 mm), and while it is in, the point follows the surface. The
   chords are one table (`SCREEN_TABLE`), naming the hand's grip and trigger and the four
   actions, so a game rebinds them in its action map (INP-1). `air` held makes motions
   count, so moving a mouse to aim is not a fan; `both` makes one device two hands side by
   side (cursor left brings them together, right pulls them apart, up and down turns them
   against each other).
6. Templates: resource `GestureTemplates`, each a path (viewer frame: x right along the
   viewer's heading, y up), one or two hands (the second mirrored), a shape and a band. A
   finished motion is resampled to 16 points, centred and scaled to per mille of its size,
   and compared by mean distance (default tolerance 150). A matched template wins over the
   first set's reading of the same motion.
7. Scripted gestures: an `input_script` step with `gesture` expands (`gesture_steps.rs`) into
   the hand steps that make it on the hand's device, within 120 ticks; a tracked two-hand
   gesture moves the `pair` hand too. Hand steps gain `push`, `cup`, `air`, `both`, `roll`
   (a tracked pose turned about x, through a new `tracked_pose_events` beside the headset
   module's `tracked_events`, which is unchanged) and screen-space cursor glides.
8. `hand_state` adds each hand's band and four latest gestures (only for hands with
   `HandGestures`, so its output for other scenes is unchanged).

## Rejected

- One recogniser per device: three copies of every threshold, and a pad that cannot reach a
  mouse's speeds would never strike. One sample with a device-independent plane keeps one
  copy.
- Floats in the recognisers: fine on one machine, but thresholds compared after long sums
  differ in the last bit between compilers that fuse multiply-adds; integers cannot.
- Contact from the pointing ray for tracked hands: the ray follows the controller's -Z, not
  the palm, so a press on a table would be missed while the controller points ahead.
- Two-hand gestures from a mouse by two cursors: a mouse has one. `both` mirrors one.
- Adding a field to `Hand` or `HandFeedback`'s `Feedback`: a new variant of the plain
  `FeedbackKind` enum (not a component) and new optional components change no hash.

## Consequences

Two hands with gestures cost one sample each and, for a tracked hand moving outside a
surface, one ray of the length it moved; the pair adds a few integer products. Scenes
without `HandGestures` run exactly as before (the gestures step returns at once). Bare
tracked hands (finger joints, XR-3) are not read yet: gestures come from controllers, pads
and the mouse. Pad rumble for gesture pulses waits for pad rumble (INP-6).
