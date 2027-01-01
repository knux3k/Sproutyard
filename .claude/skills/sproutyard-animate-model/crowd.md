# Crowds: thousands of copies from baked poses

For many copies that only have to look alive (spectators, armies, townsfolk), bake the clips
once and draw copies with `CrowdDraw`. The GPU poses each copy; nothing is ticked or hashed.

1. Bake: `sproutyard op anim_bake_crowd '{"asset": "assets/hero.glb"}'` writes
   `assets/hero.crowd` and lists clips by number (pass `clips` to choose and order them).
   Bake again whenever the model's clips change. Its `cards` field gives the size of the
   image card atlas drawn for far copies (12 directions from level, 35 and 70 degrees up,
   8 frames a clip, at most 48 MiB); `no_cards` says why a bake has none (too many clips).
2. Add `CrowdDraw` to one entity: `bake` (relative to the scene), level edges `near` (two
   clips, full mesh), `mid` (one clip, reduced mesh; past it two-triangle image cards,
   cross-faded over the next 10 %), `far` (0: draw at any distance) in metres from the
   camera, `shadows`, and a few `copies`. `CrowdFarMesh` beside it keeps a reduced mesh
   instead of cards. Cards suit 100,000 copies and hold up from high above.
3. A copy: `position`, `yaw_degrees`, `scale`, `clip` (number), `phase` (0 to 1, so copies do
   not move in step), `speed`, `tint`, `blend_clip` and `blend` (near copies mix in a second
   clip, for example walk into run).
4. Many copies come from Rust: a hook function added with `CrowdDrawHooks::add` returns
   `CrowdCopies { entity, copies }` every frame (skill `sproutyard-add-rust-code`). On a
   round world set each copy's `up` (the way out from the centre) and its yaw with
   `up_frame`; navigation crowds on a round `NavSurface` do this already.
5. Make copies individuals (decision 0824): `CrowdLooks` beside the `CrowdDraw` names the
   parts a second colour takes (`second_parts`), the parts each hide bit takes off
   (`hide_parts`) and a patch strip (`patches`, `patch_count`, `places` in texture
   coordinates). A hook sets each copy's `second`, `faded`, `patch`, `patch_place`, `hide`;
   for navigation rows call `crowd_look` or `engine.crowdLook(crowd, row, {second: {r, g, b,
   a}, fade, patch, place, hide})`. Same draws; cards keep colour and fade; never in the state hash.
6. Give copies their own bodies (decisions 0831, 0832): bake with `channels` (each a `name`,
   `kind` length, girth, size, swell or turn, `bones`, `min`, `max`, and an `axis` or
   `depth`); fill the body table with `body_set` (values by channel name) or
   `engine.bodySet(index, bytes, stance)`; set a copy's `body` from a hook, or a row's with
   `crowd_look`'s `body` or `engine.crowdBody`. Same draws; far cards keep the bake's shape.
   Parts (0833): a body surface with one skinned mesh per place and a folder of
   `place/variant.glb` parts welded to it by `anim_bake_parts`; `CrowdParts { library }`
   beside the `CrowdDraw` draws near and mid copies as parts, each body's choice set with
   `body_set`'s `parts` or `engine.bodyParts(index, bytes)` (0 the surface), in one draw.
   Groups, cuts (255 nothing; cap the place, 255 its `past`) and `@under`/`@over` worn
   parts: 0847; `body_set` with `library` refuses a hole. Materials go into one atlas
   (`atlas` side, uvs in 0 to 1), see-through or glowing ones a draw each (0849).
   A library of few large places in `CrowdMidParts` draws from `near` to `mid`:
   `mid_parts`, `bodyMidParts`: 0993.
7. Let rows lie, sit or kneel (0953): bake the clip, a lying one with the body's middle on the
   origin (from the feet, far cards blur), then `engine.crowdPose(crowd, row, {clip,
   yaw_degrees})` (`null` ends it) or `crowd_look`'s `clip`. Stop the row first.
8. Turn a copy into a real character: settle its `blend` to 0 or 1, take it out of the list,
   and spawn the model with an `Animator` whose layers are
   `engine_anim::crowd::swap_layers(bake, copy, seconds)`; it continues within 2 cm.

Copies that step their own legs: page `events.md`. Check with `observe_screenshot` near and
far. Copies are opaque, without morph targets.
