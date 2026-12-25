# 0847: Place groups, cut limbs and worn layers in a part library

Status: accepted (ANI-14, third part).

## Problem

A body made from parts must also be able to take one part over several places (a whole
hand, a fused tail), to end a limb at any joint, to lack a chain altogether, and to wear
things (a sleeve, a coat) that fit every body plan and every shape the channels give.

## Decision

- Groups: `anim_bake_parts` field `groups` names a group and its two or four smaller places.
  A group has no surface of its own; its parts live in a folder named as the group and weld
  to the outer edge of its smaller places together. A body that picks a group variant draws
  that part instead of the smaller places; byte 0 on the group lets each smaller place choose.
- Nothing: a place byte of 255 draws nothing there and no worn part over it. Each place in
  the library lists the places further out on its chain (`past`, from the bake's skeleton: a
  place's main joint is the one carrying most of its surface's weight). A body that ends a
  limb at a place picks that place's cap and writes 255 at every place past it.
  `PartLibrary::check_body`, and operation `body_set` when given `library`, refuse a place
  showing its surface next to a place past it that draws nothing (an open hole) and name the
  cap to use. The bones of a chain that draws nothing are still posed; skipping them is a
  later saving.
- Worn layers: files in the part folder's `@under/<place>/` and `@over/<place>/` folders are
  worn parts. Each vertex takes the skin weights of the nearest vertex of its place's surface,
  so a worn part bends and takes every shape channel as the body under it, on copies and full
  characters alike. One sitting less than `clearance` (default 0.5 mm) outside the surface is
  refused with its name and where. Worn parts named in `covers` (`over/place/thing`) hide
  their place's surface while drawn. A worn thing is a set of worn parts, one per place it
  covers, so a body that lacks a place draws none of that place's pieces.
- A body's bytes: a variant per place, then one byte per place for the under layer and one
  for the over layer (0 none, `k` the `k`-th worn part in name order). So the record grows by
  one byte per place per layer used, at most three times 512 bytes. A place has at most 254
  variants, as 255 is nothing.
- The clearance is checked against the neutral surface. The plan's check at the extreme
  shapes is left out: every worn vertex follows the same joints and weights as the surface
  next to it, so the channels move both alike, and `swell` is the one kind that can close the
  gap (by its stated depth), which the game sees in its own channel table.

- `project_validate` (and `scene_validate`) warn `crowd.parts_unusable` on a `CrowdParts`
  whose library is missing or not a library, was made for another bake, sits on a bake with no
  body section, or holds a part skinned past the bake's joints (the bake was made again after
  the library, so its parts no longer meet the surface).

## Consequences

A picture test draws 30 bodies cut at the middle joint with a cap, 30 with a sleeve and 30
with both, and each matches a crowd of the same whole model (a stump, a body with a sleeve)
pixel for pixel on the software renderer. Unit tests cover groups, the past lists, the hole
check and the refusal of a worn part on the surface.
