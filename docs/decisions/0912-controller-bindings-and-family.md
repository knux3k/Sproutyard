# 0912: Grip by force on Index, trackpad press as primary, and which controller is in a hand

Status: accepted. Changes bindings from 0190 (OpenXR) for every game.

## Problem

- The Index controller's `squeeze/value` follows how far the sensed fingers curl, so a grab
  depends on finger sensing a player cannot see or trust. Its `squeeze/force` is how hard the
  grip is pressed.
- The HTC Vive and Windows Mixed Reality controllers have no face buttons, so `primary` was
  bound to nothing on them and a game's main button did nothing.
- A game cannot tell which controller is in a hand, so it cannot tune, say, a grip threshold
  to the controller (a Vive grip is a click, a Touch grip a trigger, an Index grip a force).

## Decision

- Index: `squeeze` binds to `input/squeeze/force`.
- Vive: `primary` binds to `input/trackpad/click`, and `thumbstick_click` is no longer bound
  there (it was the same press). Windows Mixed Reality: `primary` binds to
  `input/trackpad/click`; its thumbstick keeps `thumbstick_click`.
- Every path was checked against the OpenXR registry (`xr.xml`).
- The headset sets the directly set actions `xr.left.controller` and `xr.right.controller` to
  a family number (`engine_xr::controller::FAMILIES`) when the runtime reports a change of
  interaction profile. 0 is none, a hand-only profile or an unknown family. Numbers never
  change meaning, and new families get new numbers at the end. Families the engine does not
  bind yet (the HP Reverb G2, Vive Cosmos and Focus 3, Pico 4, Touch Plus and Pro) already have
  numbers, so adding their bindings later changes no number. Because they are actions, every
  recording carries them, and a replay or a scripted test sets them as it sets poses.
- The SteamVR stand-in (0910) now drives the Index grip force from the scripted squeeze as
  well, so a scripted grab still arrives through SteamVR.

## Consequences

- An Index grab now needs a press, not a curl: a game that grabbed on a light curl needs a
  firmer squeeze. A Vive or Windows Mixed Reality player now has `primary` on the trackpad
  press. Runtimes that let players rebind (SteamVR) still can.
- No `unsafe`: the `openxr` crate wraps reading the current interaction profile.
