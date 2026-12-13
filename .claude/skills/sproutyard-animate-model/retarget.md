# Clips from another character (retargeting)

## The shared clip library

The CC0 pool has `humanoid-clips` (`asset_search` tag `clips`): a skeleton with no mesh and
the clips `idle`, `walk`, `walk_back`, `run`, `jump`, `fall`, `land`, `hit`, `die`, `wave`,
`cheer`, `sit`, `carry`, `pick_up`, `interact`, all in place (no root travel). Any humanoid
model with clips works as a library too.

## Which bone is which

`anim_humanoid { asset }` finds 21 roles (hips, spine, chest, neck, head, shoulder, upper
arm, lower arm, hand, upper leg, lower leg, foot, toes, `_l` and `_r`) by bone name, checks
the shape (chains, sides, feet below hips) and answers the bones, `missing`, `up`,
`forward`, leg and arm lengths and `problems`. When a name is not found or is wrong, write
`<model>.humanoid.json` next to the model with `write: true` and fix it there:
`{"format": "sproutyard.humanoid", "version": 1, "bones": {"hand_l": "L_Wrist"}}`. `""`
means the model has no such bone. `project_validate` checks the file.

## Copying clips

`anim_retarget { source, target, out, clips, rename }`: copies `source`'s clips onto
`target`'s skeleton and writes a .glb (`out`, default the target itself). Rest poses,
proportions and facing may differ; hips travel is scaled by leg length, and feet that stand
still in the source stand still in the target (`plant_feet`, default true). `clips` picks
some (default all); `rename` gives new names, e.g. `{"walk": "Walking_A"}` for a graph
written for other names; `keep` (default true) keeps the target's own clips unless a copied
one has the same name; `fps` (30) is the key rate. The same inputs always give the same
bytes.

The answer lists each clip with `keys` and `slide_cm`: how far a planted foot slides beyond
what the source foot did. Above about 3 cm, look at the clip; a wrong role in the humanoid
file is the usual cause. `unmatched` names roles only one of the two fills (they keep the
target's rest pose). Refused: codes `anim.humanoid`, `anim.humanoid_file`, `anim.retarget`.

## A generated character

A generation recipe with `"model": {"rig": true, "clips": {"library": "<path to the
library .glb, from the recipe folder>", "only": ["idle", "walk"], "rename": {}}}` gives the
rigged model the clips in the same run; provenance notes how many and the worst slide. A
changed library makes the model out of date. Needs a provider that can rig (skill
`sproutyard-generate-assets`).

## Checks

- `anim_clips` on the written model lists the clips; play one and take `observe_screenshot`
  at two `ticks` values.
- Look at a pinned pose (`anim_pose`): elbows and knees stay on their own side and outside
  the body.
