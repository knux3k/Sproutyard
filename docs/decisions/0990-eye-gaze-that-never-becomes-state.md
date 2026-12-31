# 0990: Eye gaze for showing things, never as game state

Status: accepted. Builds on 0190 (OpenXR), 0688 (player options outside the state), 0706
(`GameShaderFrame`).

## Problem

Some headsets tell an app where the player looks (`XR_EXT_eye_gaze_interaction`). Every other
tracked pose becomes input actions, so it is recorded, hashed, saved and sent. Eye data is
private: the extension's own text calls it sensitive and wants the player's specific consent
before an app stores or transfers it. So it must not take that path, and yet a game needs it
to show things and to let the eyes pick something.

## Decision

- **One place.** The headset loop makes a `Gaze` each frame (a ray and a `GazeStatus`) and
  hands it to the one function the game registered with `EngineBuilder::eye_gaze`. It is an
  argument, not a resource, so no system, script, operation or save can reach it. `Gaze` has
  no `Debug`, so it does not slip into a log line. Eye-tracked foveation (XR-2) will read the
  same value in the loop.
- **What comes back.** The function sees the world read-only. `GazeOut::show` sets values in
  `GameShaderFrame`, which is render data outside the hash. `GazeOut::choose` presses an
  ordinary action for one tick: that is recorded, hashed, replayed and sent, and holds a whole
  number, so a direction is not passed on by mistake. At most 8 actions a tick, each once, so
  a paused game's queue does not grow.
- **When.** After the frame's ticks and before drawing, so a shown value fits the picture. A
  choice acts on the next tick, up to one frame later than a button. It is not called while a
  scene loads (0918), as no input is read then.
- **Consent.** The player's setting `xr.eye_gaze` is off by default and read every frame. The
  gaze action sits in an action set of its own that is synced only while the setting is on,
  because a runtime may ask for calibration at the first sync with it. The extension is
  requested only for a game that registered a function. The game asks the player in its own
  words.
- **Statuses:** `NotOffered`, `Off`, `NotGiven`, `Lost`, `Tracked`. OpenXR reports a withheld
  permission, sharing switched off and a missing eye tracker the same way (the action is
  inactive), so `NotGiven` covers all three. Only a fully tracked pose is `Tracked`; the
  poorer pose the extension allows is `Lost`, because it is not meant for aiming.
- **What a run says.** The report's `eye_gaze` and the label `{setting:xr.eye_gaze.status}`
  hold `on`, `off`, `not_given` or `not_offered`, never a ray. `xr --probe` says whether the
  runtime lists the extension.
- **Tests.** `xr --gaze <file>` plays scripted eyes. It is a file of its own, since everything
  in an inputs file becomes state, and the runtime is then not asked for real eyes.

## Left out

- The system check for an eye tracker (`XrSystemEyeGazeInteractionPropertiesEXT`), which would
  split "no eye tracker" from the other two reasons. It needs a new `unsafe` block, for the
  owner to review first.
- The sample's own time (`XrEyeGazeSampleTimeEXT`), also `unsafe`.
- TypeScript access: whatever a script did with a gaze could change the state.

## Limits

- A game can still leak what it is given: its function could turn a direction into numbers and
  choose those. The engine makes the private way the easy one and cannot force it.
- Never run with real eyes. The simulated headset's runtime does not list the extension, so
  only scripted eyes and `not_offered` are proven there. See `UNVERIFIED.md`.

## Tests

- `engine-xr` `gaze::tests`: every status, bad scripts, one press per tick, the limits.
- `engine-openxr`: a tracked, a poor and a missing pose told apart; the ray placed in a turned
  and scaled rig.
- `engine-cli` `tests/xr.rs`: the same state, recording and save with and without gaze; a
  choice replays to the same hash without it; on the simulated headset, the setting on and
  off, and `not_offered`.
