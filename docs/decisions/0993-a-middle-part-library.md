# 0993: A second, coarser part library between near and mid

Status: accepted (ANI-14, sixth part). Adds to 0834 and 0835; changes nothing without the new
component.

## Problem

At mid every place of a body still draws one piece: a reduced part or the place's surface
(0835). A body cut into 200 places so that its near parts can vary therefore costs 200
instances at 30 m as it does at 3 m, and pieces under the simplifier's 64 triangles are
drawn whole, so the finer the cut, the less the mid level saves. A game could draw two crowds
with two bakes and sort its copies between them itself; the engine already knows the
distances.

## Decision

- A component `CrowdMidParts { library }` beside `CrowdParts`. Copies nearer than `near` draw
  from `CrowdParts`' library, copies between `near` and `mid` from this one. It is a component
  of its own, not a field of `CrowdParts`: a new field on a promised component changes every
  hash of a scene that has it (`docs/ai/COMPATIBILITY.md`).
- Both libraries are ordinary `anim_bake_parts` files made for the same crowd bake, so they
  share its joints, shape channels, looks and the body's row in the body table. The middle one
  is baked from the same body surface cut into fewer, larger places. Its
  pieces are made for that distance, so the rules of 0835 do not touch them: every piece the
  row names draws, however small (`large` is not read), and none is reduced again.
- **The game names the middle variants**: a second row of bytes per body
  (`BodyTable::set_mid_parts`, `body_set`'s `mid_parts` and `mid_library`,
  `engine.bodyMidParts`), laid out as the first row is: a byte
  per place, then a byte per place for the under and the over worn layer. The other way, a table made at bake
  time from each full variant to a middle one, was not taken: a whole limb stands for many
  places at once, each with its own variant, and only the game knows which whole limb suits
  that mix. The row costs a byte per middle place, and the file format does not change.
- A body with parts but no middle row draws at mid from the full library, as without the
  component. A body with neither draws the middle surface.
- **Limbs stay ended without the game's help.** When the two libraries load, each full place
  finds the middle place its surface lies in (`engine_assets::part_mid::homes`: nearest
  surface from up to nine triangle centres). For a body with a 255 in its first row:
  - a middle place whose full places all draw nothing draws nothing, whatever the row says;
  - a middle place that lost only some draws the variant its row names (a stump of its own);
    with the row at 0 it draws its full places instead, caps included, as mid did before.
- Every full place, and every full group, must lie in one middle place. A pair of libraries
  where one lies across two is refused by name: the renderer reports it and draws mid from the
  full library, and `scene_validate` warns `crowd.parts_unusable`.
- A cap may carry an ending (`none_a`), so a place can have several. Such caps now draw at mid
  whatever their size, as `none` did, in any library: the surface in a cap's stead would show
  the limb it ends.
- The level a copy draws at changes whole at `near`, as before.

## Consequences

The crowd's copies are written once, as before, and each level with a middle library adds one
multi-draw per slot of that library (and one more while some body draws full places at mid).
Without the component the lists, draws and images are those of 0849.

Cost, from `middle_library_cost` (release build, render CPU of both eyes, 4 cloud cores with
the software renderer; 1,000 bodies of 200 places: 49 near, 391 at mid, the rest cards; the
middle library has 25 places; medians of 40 frames, the three ways taking turns):

| way | render CPU | draws | instances |
|---|---|---|---|
| one library | 1.64 ms | 6 | 88,600 |
| with a middle library | 0.95 ms | 6 | 20,175 |
| two crowds, sorted by the caller | 0.99 ms | 8 | 20,350 |

GPU time was not measured. `a_middle_library_draws_between_near_and_mid_and_keeps_limbs_ended`
compares each case above with a whole model of the same shape, and copies nearer than `near`
bit for bit with a crowd that has no middle library.

Limits: a limb that is cut short with its row at 0 costs its full places at mid. Those meet
the middle pieces without a gap only where both surfaces share their edge vertices, so cut
both from one mesh. The two rows are not checked against each other: a row that names a whole
arm for a body whose hand is missing draws the hand.
