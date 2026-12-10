# 0727: Native Steam Frame controller profile, with the existing profiles as fallback

Status: accepted

## Problem

The Steam Frame's controllers had no profile of their own. SteamVR remaps a Touch or generic
binding onto them, so the engine worked, but a native profile lets the runtime use the real
layout (d-pad and View on the left, A/B/Menu on the right) and lets players rebind it.

## Decision

- When the runtime lists `XR_VALVE_frame_controller_interaction`, the instance enables it
  (by name: the openxr crate has no typed field) and suggests bindings for
  `/interaction_profiles/valve/frame_controller_valve` with the same engine actions as the
  other families: trigger, squeeze, thumbstick and click, grip and aim poses, haptics.
  Primary is A (right) and d-pad down (left), secondary is B (right) and d-pad up (left),
  menu is Menu (right) and View (left), matching how SteamVR remaps Touch.
- Without the extension nothing changes: the five existing profiles stay, and SteamVR's own
  fallback (generic, then Touch) still applies.
- `xr --probe` reports `frame_controller_profile`.

## Consequences

Unchecked: no Frame has run it. The paths come from Valve's Steam Frame input and custom
engine documentation. A headset check should confirm the d-pad and View buttons.

## Testing from a Frame with no keyboard

The owner tests by streaming the PC desktop to the Frame, where the controllers drive the
desktop, not the game. A `sproutyard xr` run is an OpenXR app: SteamVR must be the active
OpenXR runtime and the headset's own SteamVR session running (not desktop streaming), and the
game starts on the PC, from a shortcut or a Steam entry, with no keys needed. Until a launcher
is set up the headset check waits for that. No setting of the engine's matters here.
