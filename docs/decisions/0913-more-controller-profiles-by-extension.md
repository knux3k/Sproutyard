# 0913: Six more controller families, each only when the runtime offers its extension

Status: accepted. Builds on 0190 (OpenXR), 0727 (Steam Frame profile by extension) and 0912
(controller family numbers).

## Problem

The HP Reverb G2, HTC Vive Cosmos and Focus 3, Pico 4, and Meta Touch Plus and Touch Pro
controllers have their own interaction profiles. Without bindings for them, a runtime has to
fall back to another family's bindings, and that may leave buttons unbound or bound wrong.
Each profile exists only with its extension. A runtime refuses suggested bindings for a
profile whose extension is off, and some runtimes fail the whole call.

## Decision

- `engine_openxr::controls::EXTENSION_PROFILES` lists (extension, profile, bindings) for:
  - `XR_EXT_hp_mixed_reality_controller`
  - `XR_HTC_vive_cosmos_controller_interaction`
  - `XR_HTC_vive_focus3_controller_interaction`
  - `XR_BD_controller_interaction` (only its `pico4_controller` profile)
  - `XR_META_touch_controller_plus`
  - `XR_FB_touch_controller_pro`
- The instance turns each extension on only when the runtime lists it. Bindings are suggested
  only for the profiles turned on. `sproutyard xr --probe` lists them as
  `extension_controller_profiles`.
- All six bindings follow Touch's layout: X and Y on the left are `primary` and `secondary`,
  A and B on the right are the same, and the grip is analog. The Cosmos grip is a click, as
  the profile has no grip value. The HP's menu is on both hands; on the rest it is on the left.
- The paths were checked against the OpenXR registry (`xr.xml`). The engine keeps an OpenXR
  1.0 instance, so it uses the extension paths, not the 1.1 core names. Both names already
  share a family number (0912).

## Consequences

- No `unsafe`: the `openxr` crate has typed fields for these six extensions.
- None of the six has been tried on its controller. A runtime that lists an extension and
  still refuses the bindings shows up in `refused_controller_profiles`, as before.
