# 0970: A game keeps running when its window cannot be seen

Date: 2026-12-26. Status: accepted. Replaces the pause by default of 0171.

## Context

A desktop game stopped ticking while minimized, zero size or reported `Occluded` (0171). The
owner asked for games to keep playing. Losing focus alone never stopped a game, and the
headset loop never reads focus.

## Decision

- `WindowOptions::run_in_background` is true by default, so `sproutyard run` and packaged
  games keep ticking at the tick rate. Nothing is drawn while hidden.
- A game that wants to stop has the resource `WindowBackground { pause: true }`. It is read
  every loop turn, so a game may change it (single player pauses, shared play does not). It
  is a resource of its own so scenes and code that write `WindowControl` stay as they are,
  as with `CloseNotice` (0917). `run_in_background: false` still stops every scene.
- A hidden game that runs applies `WindowControl` and installs scene changes
  (`SceneLoading::update_unseen`). Models are waited for when frames are drawn again.
- `--run-in-background` is still accepted and changes nothing.

## Not changed

Android drops the window in the background and stays stopped (0592). A web page stops with
the browser's frame callbacks. The headset loop ticks whenever the runtime runs the session.

## Consequences

A minimized game now uses processor time and plays sound. Held keys are still released on
focus loss. Camera shots asked for while hidden wait, up to their existing limit.
