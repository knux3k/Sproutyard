# 0911: A game with its own binary plays in the headset too

Status: accepted. Amends 0140 (packaging) and 0770 (headset runs).

## Problem

`package` read whether a game plays in VR from the engine features it builds the default
binary with. A game with its own `Cargo.toml` picks its engine features there, so `package`
gave it none. Its manifest then said `"vr": false`: a packaged game with an `XrRig` always
opened a window, even with a headset connected, and the VR notes (the OpenXR loader on
Windows) were skipped. Nothing else depended on that: the player already falls back to a
window when there is no runtime or headset.

## Decision

- `Game.vr` says whether the game plays in a headset. For the default binary it is whether its
  features hold `xr`, as before. For a game with its own binary it is whether
  `package.features` names `xr`, or, with no `package.features`, whether a scene has an
  `XrRig`, the same scan that picks `xr` for the default binary.
- Such a VR game gets the package warning that its binary needs engine-sdk's `xr` feature,
  plus the loader warning on Windows.
- A binary built without `xr` that is asked to play in a headset opens a window and says why:
  on stderr and in the game's log.

## Alternatives

- Read the game's Cargo.toml for engine-sdk's `xr` feature: features can come through other
  crates and workspaces, so the scan would be guesswork. The run-time note covers it exactly.
- Fail the package when the binary lacks `xr`: the window fallback is already what a player
  without a headset gets, so a clear note is enough.

## Consequences

- A game with its own binary and an `XrRig` now starts in the headset when one is there.
- Proof: `cargo test -p engine-package`
  (`a_game_with_its_own_binary_is_vr_when_a_scene_has_a_headset_rig`,
  `a_vr_game_with_its_own_binary_is_told_what_vr_needs`).
