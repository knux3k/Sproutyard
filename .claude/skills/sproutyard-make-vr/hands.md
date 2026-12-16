# Hands with any device: point, grab, carry, throw

One `Hand` works with a mouse, a pad or a tracked controller, so the interaction is written
once. It reads recorded input only: runs replay to their hash.

## Scene

- `Hand` `{ source, reach, strength }` (`reach` metres, `strength` m/s; 0 = 3 m, 20 m/s).
  `source` is one of:
  - `{"Pointer": {"camera": 1, "grip": "grip", "trigger": "use", "depth": "depth"}}`: a ray
    from the pointer through the camera (0 = the camera under the pointer). Bind `grip` to
    `mouse:Left` and `depth` to `axis:MouseWheel`.
  - `{"Pad": {"camera": 1, "aim_x": ..., "aim_y": ..., "grip": ..., "trigger": ..., "depth": ...}}`:
    the stick moves a cursor across the view.
  - `{"Tracked": {"follow": 12, "grip": "grip_right", "trigger": ...}}`: the hand is the
    `XrTracked` grip entity `follow`, pointing along its -Z.
- Pick-ups: `Grabbable` with a dynamic `RigidBody`: carried by velocity, so they still
  collide (round a wall, not through it), and thrown with the hand's motion on release.
- A pointer or pad hand carries a load as high over the surface under the cursor as it
  stood, keeping its rotation; wheel down pulls it towards the camera. A tracked hand grabs
  the nearest `Grabbable` within reach. A second hand on a held load adds `HeldSecond`.

## Read and act from code

- `HandTarget` on the hand: `entity`, `point`, `distance`, `grabbable`, and `kind`
  ("Body", "Ground", "Agent", "Fluid", "Nothing"; lowercase in messages): decide what a
  grab there means.
- `HandState`: `position`, `grip`, `holding`, `straining`.
- Scripts: `hand.grab(box)` holds until `hand.release()`, whatever the grip does.
  `onMessage` gets messages of kind "hand_touch", "hand_grab" (detail `kind`, `grabbed`,
  `target`), "hand_strain", "hand_impact" and "hand_release" the next tick, on the hand's
  script and on the object's; tests see them as engine events of the same kinds.
- Operations: `hand_state` (what each hand points at and holds); `hand_grab` on a session
  (`entity` 0 lets go).
- Feedback: tracked hands get haptic pulses from the headset module; pad hands get `rumble`
  events the window plays on that player's pad.

## Test headless

Write moves as steps, not raw events: `input_script` turns them into the input a mouse, a
pad or a tracked hand would give.

```json
{"scene": "scenes/main.scene.json", "path": "tests/throw.inputs.json", "steps": [
  {"tick": 5, "hand": 10, "aim": [-3, 0.25, 0]}, {"tick": 10, "hand": 10, "grip": 1},
  {"tick": 20, "hand": 10, "aim": [2.5, 0.3, 2.5], "over": 60},
  {"tick": 90, "hand": 10, "aim": [3.4, 0.3, 1.0], "over": 6},
  {"tick": 96, "hand": 10, "grip": 0}]}
```

Then run the scene with that input (`scene_run`, `test_run` with `input`), assert events
"hand_grab", "hand_release" and "collision_started", save the run with
`session_record_save` and check the recording replays to the same `state_hash`. A pad's
cursor moves at its own speed: leave about three times the ticks between aims. End a throw
swing on the floor before the target, so the hand does not rise over it.
