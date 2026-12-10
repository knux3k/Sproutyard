# 0729: Packaged games always carry the `ui3d` feature

Status: accepted

## Problem

`sproutyard package` builds the default game binary with `--no-default-features` plus the
features `detect_features` names. `ui3d` (widget panels, `UiPanel`) was never named, so a
game with a `UiPanel` failed `package.smoke` with `scene.unknown_component`.

## Decision

- `ui3d` joins `gamepad`, `save`, `physics`, `audio` and `anim` as always on (as decision 0290
  did for those): a panel is a scene component any scene or script may add, so a text scan
  would be a guess that fails the same way when wrong.
- `RUNTIME_FEATURES`, `detect_features`, the package tests and `docs/ai/PACKAGING.md` follow.

## Consequences

Every default-binary package links `engine-ui3d`. A game with its own `Cargo.toml` still picks
its own features.
