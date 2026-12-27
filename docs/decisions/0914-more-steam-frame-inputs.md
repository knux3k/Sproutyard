# 0914: The Steam Frame's bumpers, right X and Y, and d-pad sides as engine inputs

Status: accepted. Builds on 0727 (Steam Frame profile) and 0190 (engine `xr:` inputs).

## Problem

The Steam Frame controller has buttons that no engine input reaches:

- a bumper on each hand;
- X and Y on the right hand, beside A and B;
- the left and right sides of the left hand's d-pad. Its up and down are already
  `secondary` and `primary` (0727).

A game made for the Frame has nothing to bind them to.

## Decision

- `engine_input::XR_INPUTS` gains five inputs for each hand: `bumper`, `button_x`,
  `button_y`, `dpad_left` and `dpad_right`, each 0 or 1. They are new names added at the end,
  so no existing input changes.
  - The names are `button_x` and `button_y`, not `x` and `y`, so they don't read as axes next
    to `thumbstick_x`.
- The Frame profile binds them as follows. Valve's Steam Frame input page lists each path.
  - `bumper/click`: both hands.
  - `x/click` and `y/click`: the right hand only.
  - `dpad_left/click` and `dpad_right/click`: the left hand only.
- Other controllers leave them at 0. Those without these buttons have nothing to bind. The
  left X and Y on Touch-style controllers are still `primary` and `secondary`.
- The SteamVR stand-in (0910) shows Index controllers, so it counts these five as ignored, as
  it already does for `pinch`.

## Consequences

- An action map may bind the new inputs on any headset. They only ever change on a Frame.
- Not yet tried on a Frame, the same as the rest of 0727.
