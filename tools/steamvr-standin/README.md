# SteamVR stand-in headset (decision 0910)

A SteamVR driver that shows one headset (worn, 90 Hz, no window) and two Index-style
controllers, moved by `sproutyard standin <script>` over 127.0.0.1. With it, a VR game runs
under SteamVR on a PC with no one wearing a headset.

- `driver/standin.cpp`, `driver/udp.h`: the driver (C++17, the shape of Valve's BSD-3 sample
  drivers, reviewed by the owner before it was merged). The wire format is
  `crates/engine-standin/src/wire.rs`.
- `sproutyard_standin/`: the folder SteamVR loads (manifest, the headset's input profile);
  the build adds `bin/<platform>/` and `LICENSE-openvr`.
- `test/host.cpp`: a fake vrserver that loads the driver as SteamVR does; `test.sh` runs it
  against the real player and `test/check.py` checks what it saw.
- `install.ps1`: adds and removes the driver with SteamVR's `vrpathreg`, backing up
  `openvrpaths.vrpath` and `steamvr.vrsettings` first.

## Build and test

    ./fetch-openvr.sh                 # OpenVR SDK header, pinned tag and SHA-256
    cmake -S . -B build && cmake --build build --config Release
    ./test.sh                         # needs target/debug/sproutyard; SANITIZE=1 on Linux

The Windows driver must be built with MSVC: SteamVR calls it through MSVC's C++ ABI (MinGW
passes struct returns differently). CI's `stand-in driver` job builds it and keeps it as an
artifact.

## Use on a PC

1. Close SteamVR. `.\install.ps1 -Driver <build>\sproutyard_standin` (prints its backup folder).
   CI's artifact unpacks without that folder: give the folder it was unpacked into.
2. `sproutyard standin script.json` (waits up to 120 s for the driver).
3. Turn SteamVR's dashboard off, start SteamVR, then the game (`sproutyard xr <scene>` or a
   packaged VR game). Controllers reach a game only while its session is `focused`
   (`session_states` in the report), and an open dashboard takes the focus. With SteamVR
   closed, set `"dashboard": {"enableDashboard": false}` in `steamvr.vrsettings`; step 5
   puts the file back. The `Room Setup` alert does no harm.
4. When the player ends, the devices drop out within a second. Restart SteamVR to get the real
   headset back; with the player not running the driver tells SteamVR it found no headset.
5. Take it out: `.\install.ps1 -Remove`; `.\install.ps1 -Restore <backup folder>` puts both
   SteamVR files back exactly.

The driver's manifest has `alwaysActivate: false`, so a real headset that is on and linked
should win over it. Check that first on a new machine.

## What it cannot show

Real display timing and reprojection, the lenses, comfort, tracking noise, wireless lag and
finger tracking. SteamVR's grip pose is the device pose moved by the Index profile's grip
offset, so in-game grip positions differ from the script's by a few centimetres.
