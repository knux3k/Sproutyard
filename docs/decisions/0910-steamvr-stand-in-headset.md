# 0910: A stand-in headset for SteamVR, played from a script

Status: accepted. Builds on 0190 (OpenXR) and 0707 (headset frame report).

## Problem

A VR game can be tested without a headset in three ways today, and none of them goes through
SteamVR as a worn headset does. Scripted poses go straight into the simulation (no runtime).
Monado's simulated headset runs OpenXR on Linux in CI (no SteamVR, no SteamVR bindings).
SteamVR's own null headset is a desktop window: it runs at the monitor's rate, is never
reported as worn (the session never reaches focused) and has no controllers. So the 90 Hz
loop, SteamVR's controller bindings and the worn-headset session states are only seen with a
person wearing the headset.

## Decision

- Two halves. A SteamVR driver, `sproutyard_standin`, shows SteamVR one headset and two
  controllers; `sproutyard standin <script>` (crate `engine-standin`) plays a script into it.
- The script is the engine's own input-events file: `xr.head.*`, `xr.left.*`, `xr.right.*`
  poses, `xr:<hand>/<input>` controller inputs and `standin.worn`. The file that drives a
  scripted in-game test can drive SteamVR. Poses move in a straight line between one source's
  keys (smooth at 90 Hz); buttons hold. Aim poses and `pinch` are counted as ignored.
- The two talk over 127.0.0.1 UDP in fixed little-endian datagrams (`engine_standin::wire`):
  one frame per display period to the driver; status (frames, vsyncs, presents, devices) and
  every haptic pulse back. The player's report carries them.
- The headset has a proximity sensor that reads worn (a script can take it off), and is a
  virtual display with its own 90 Hz clock (`IVRVirtualDisplay`), so the compositor is paced
  at 90 Hz with no window and no monitor. The controllers are shown as Index controllers
  (`knuckles` and Index's input profile), so a game's bindings for
  `/interaction_profiles/valve/index_controller` apply and SteamVR's binding screen works.
- The driver is a small C++ library from the shape of Valve's BSD-3 sample drivers, not Rust.
  SteamVR drivers are C++ interfaces called through vtables; doing that in Rust means building
  the vtables by hand, a few hundred lines of `unsafe`. In C++ it is ordinary code, and the
  Rust side has no `unsafe`. The C++ comes to the owner for review before it is merged (the
  rule for `unsafe` applied to native code inside SteamVR), and lands in `tools/steamvr-standin/`
  with a fake vrserver that tests it without SteamVR.
- Safe beside a real headset: the driver tells SteamVR it found no headset unless the player's
  marker file (`%LOCALAPPDATA%\Sproutyard\standin.txt`) was written in the last 10 seconds.
  The player rewrites it every second and removes it at the end, so a killed player leaves a
  marker that goes stale. When the player stops mid-session the devices read as disconnected
  within a second. The driver is added and removed with SteamVR's `vrpathreg adddriver` and
  `removedriver`; nothing edits `steamvr.vrsettings`.

## Alternatives

- Pure Rust driver: hundreds of lines of `unsafe` vtable glue for no gain in what it tests.
- An existing open driver (full streaming drivers such as ALVR): far larger than needed and
  not built to be scripted.
- Our own OpenXR runtime: declined by the owner; it would not test SteamVR at all.
- SteamVR's null headset: not worn, monitor-paced, no controllers (see Problem).

## Consequences

- What it shows: SteamVR session states with a worn headset, the 90 Hz frame loop and the
  engine's frame report under SteamVR's compositor, controller bindings and haptics through
  SteamVR, the VR manifest and packaging path, all from a script with no one present.
- What it cannot show: the real display's timing and reprojection, the lens look, comfort,
  tracking noise, wireless streaming lag and finger tracking. Those still need a short session
  with a worn headset.
- SteamVR's grip pose is the device pose moved by the Index profile's grip offset, so in-game
  grip positions differ from the script's by that offset (a few cm); a test compares with a
  tolerance, or records it once and subtracts it.
- The owner reviewed and approved the driver's C++ before it was merged (2026-12-24).
- Proof (driver): `tools/steamvr-standin/test.sh` (CI: `stand-in driver` on Linux and on
  Windows built with MSVC, and the full run against the player in the `xr` job).
- Proof (player): `cargo test -p engine-standin` (wire layout at fixed offsets, script timeline,
  a run against a fake driver over a real socket, the marker coming and going, no driver as a
  clear `standin.no_driver`).

## Fetching the header (2026-12-25)

`fetch-openvr.sh` keeps a header that is already there when it has the pinned SHA-256, so no
network is needed. Otherwise it downloads the header, retrying: curl retries 5xx and dropped
connections, and the script tries three times, waiting 10 s and then 20 s. CI caches
`third_party/` with a key taken from the script, so changing the pin changes the key.
raw.githubusercontent.com had answered 503 and failed the stand-in job on main and on pull
requests.
