# 0770: A headset run does everything for the player that a window run does

Status: accepted. Amends 0190 (OpenXR), 0076 (saves), 0510 (bindings), 0611 (settings),
0612 (crash folders) and 0619 (mods).

## Problem

A packaged VR game that found a headset took its own path before the player's files were
opened. It never saved, never read or wrote settings and bindings, laid no mods and kept no
crash folder, and said nothing about it. The same game in a window did all of it, so no
window test could show the fault.

## Decision

- What a run does between ticks for the player (bindings, settings, saves, asks, sound, the
  crash keeper's inputs) is one type, `render::Live`, opened by `Live::open` and closed by
  `Live::finish`. The window and the headset both use it.
- `XrHooks::inputs` hands the frame's controller and pose events to the host, which feeds
  them. Buttons and sticks go through the bindings as a gamepad's do; poses are queued as they
  are.
- `play_at` starts the headset run itself, after mods are laid and inside the panic guard.
  No runtime or no headset (`xr.no_*`) falls back to the window with the same crash keeper.
  A bounded run is a device check and stays in the window.
- `sproutyard xr` takes `--saves`, `--bindings` and `--settings` as `run` does.

- A scene that asks a model (0665) gets its scripted fallback answers in the headset: a
  provider's answer is waited for between frames, which would freeze the view.

## Alternatives

- Copy the missing calls into the headset loop: the two lists would drift apart again.
- Let the OpenXR crate know about saves and settings: it would depend on half the engine.

## Consequences

- A new per-run service is added in `Live` and works in both.
- Proof: `SPROUTYARD_XR_RUNTIME=1 cargo test -p engine-cli --test xr` with a simulated headset
  (`a_headset_run_saves_and_keeps_settings_on_an_openxr_runtime`); a packaged copy of the VR
  example, played in the same simulated headset, wrote its autosaves, log and crash snapshot.
  Not worn.
- Open: a crash folder from a headset run does not name the GPU.
