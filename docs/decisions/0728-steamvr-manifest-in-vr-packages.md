# 0728: Windows VR packages carry a SteamVR application manifest

Status: accepted

## Problem

The owner tests VR from a Steam Frame that streams the PC desktop, with no keyboard. While
streaming, the controllers drive the desktop, and there is no switch to game input. A VR game
started from the desktop cannot be started from inside the headset.

## Decision

- A `windows-x64` package of a game with an `XrRig` (`xr` feature) writes
  `<game>.vrmanifest` beside the executable: `app_key` `sproutyard.<game>`, `launch_type`
  `binary`, `binary_path_windows` the executable, the title as name. Fields follow
  published SteamVR manifests.
- The README says how to use it. The engine does not register the manifest itself: that is
  OpenVR's `AddApplicationManifest`, a foreign C call (RULES.md: unsafe needs review).

## Consequences

Unchecked: no real SteamVR has listed this manifest, and how a manifest is added without
keyboard or code (SteamVR settings, or a Steam non-Steam shortcut) is to be settled in the
owner's headset session. The Linux ARM64 Frame package starts through Steam's own library.
