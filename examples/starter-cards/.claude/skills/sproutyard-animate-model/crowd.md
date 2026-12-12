# Crowds: thousands of copies from baked poses

For many copies that only have to look alive (spectators, armies, townsfolk), bake the clips
once and draw copies with `CrowdDraw`. The GPU poses each copy; nothing is ticked or hashed.

1. Bake: `sproutyard op anim_bake_crowd '{"asset": "assets/hero.glb"}'` writes
   `assets/hero.crowd` and lists clips by number (pass `clips` to choose and order them).
   Bake again whenever the model's clips change.
2. Add `CrowdDraw` to one entity: `bake` (relative to the scene), level edges `near` (two
   clips, full mesh), `mid` (one clip, reduced mesh), `far` (0: draw at any distance) in
   metres from the camera, `shadows`, and a few `copies`.
3. A copy: `position`, `yaw_degrees`, `scale`, `clip` (number), `phase` (0 to 1, so copies do
   not move in step), `speed`, `tint`, `blend_clip` and `blend` (near copies mix in a second
   clip, for example walk into run).
4. Many copies come from Rust: a hook function added with `CrowdDrawHooks::add` returns
   `CrowdCopies { entity, copies }` every frame (skill `sproutyard-add-rust-code`).
5. Turn a copy into a real character: settle its `blend` to 0 or 1, take it out of the list,
   and spawn the model with an `Animator` whose layers are
   `engine_anim::crowd::swap_layers(bake, copy, seconds)`; it continues within 2 cm.

Check with `observe_screenshot` near and far. Copies are opaque (tint alpha is ignored) and
draw their meshes without morph targets.
