---
name: sproutyard-make-vr
description: VR headsets through OpenXR, hands, grab and throw, VR movement. Use when a game needs VR.
---

# Make a game playable in VR

VR is optional data on top of a normal scene. Tracked poses arrive as input actions, so a
headset run records and replays like any other run, and tests need no headset.

## Scene

1. A rig entity: `XrRig` (`height_offset` 0 when standing) and a `Transform` placing the play
   space in the world. Add `XrLocomotion` for movement: action names for `move_x`, `move_y`,
   `turn`, `teleport` (empty string turns a part off), `turn_mode` "Snap" (most comfortable),
   "Smooth" or "Off", `vignette` 0..1.
   To walk by physics (walls, slopes, gravity, round worlds), add `XrCharacter` (`body`: an
   entity with `CharacterController`, plus `PlanetCharacter` on round worlds; `follow_head`
   true for standing play): the stick, room-scale steps and teleport then move the body and
   the rig follows it, upright on the body's ground. Give the body empty move actions.
2. The head: `XrTracked` with `source` "Head" and `rig` set to the rig's id, plus `Camera`
   (near about 0.05) and `AudioListener`. Add `SoundHead` to hear above, below and behind:
   page `head-sound.md`.
3. Hands: `XrTracked` with sources "LeftGrip" and "RightGrip", each with `XrHand` (`grab_action`,
   `grab_radius` about 0.15, `throw_scale` 1) and a `Model`.
4. Pick-ups: `Grabbable`. With a dynamic `RigidBody`, `Velocity` and `AngularVelocity` they
   keep colliding while held and fly when released.
5. Action map: bind actions to `xr:left/...` and `xr:right/...` (`trigger`, `squeeze`,
   `thumbstick_x`, `thumbstick_y`, `thumbstick_click`, `primary`, `secondary`, `menu`,
   `pinch` for hand tracking). Keep keyboard bindings too, for desktop runs.

For one interaction that also works with a mouse or a pad (point, grab, carry, throw,
two-hand holds, what a hand points at, scripted hand steps), use `Hand` with a "Tracked"
source instead of `XrHand`: page `hands.md`. What a hand is doing (press, stroke, scoop,
clap, a game's own gestures) from any device: page `gestures.md`.

Use `project_schema` for exact fields of `XrRig`, `XrTracked`, `XrHand`, `Grabbable`,
`XrLocomotion` and `XrCharacter`.

## Test without a headset

- Script poses as directly set actions `xr.<source>.px` .. `xr.<source>.qw` and
  `xr.<source>.tracked` (sources `head`, `left`, `right`, `left_aim`, `right_aim`; metres in
  play space, -Z forward) plus `xr:` inputs, in an inputs file passed to `scene_run`; check
  `Transform` of the held object and the rig, and that two runs give the same `state_hash`.
- Register a stability mode with `views` 2 for the VR scene.

## On a headset

1. `sproutyard xr --probe`: runtime, headset name, eye size, hand tracking. Error
   `xr.no_runtime` means no loader or no runtime; `xr.runtime_refused` (SteamVR) or
   `xr.no_headset` means the headset is off, asleep or not linked. Without a loader beside the
   exe, set `SPROUTYARD_OPENXR_LOADER`; SteamVR's default folder is also searched.
2. `sproutyard xr <scene> --record vr.inputs.json`: plays until the player quits from the
   runtime's menu. Replay it headless to reproduce a bug exactly.
3. No one to wear it: the SteamVR stand-in headset (0910, `tools/steamvr-standin/README.md`;
   a PC install needs the owner's OK). `sproutyard standin <inputs.json>` (poses and `xr:`
   inputs as above, plus `standin.worn`), then SteamVR, then the game.
4. Scene changes and save loads show the `LoadingCard` in the world (0918, 0919).
5. Only a person wearing the headset can judge comfort, display timing and hand tracking;
   ask them, with a list of what to try.
6. `sproutyard xr <scene> --create [--prompts list.json]` (decision 0730): a panel of preset
   prompts (JSON list, up to 8) pressed with the trigger lasers sends one to the Studio agent;
   the world follows its edits live, with undo and stop. Needs an `XrRig`. Check without a
   person: `--create-pick 0` and `SPROUTYARD_STUDIO_AI` set to a stand-in command.

## Shipping

Put the OpenXR loader (`openxr_loader.dll` on Windows) next to the game's executable.
