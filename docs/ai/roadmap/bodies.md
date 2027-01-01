# Roadmap: bodies built from shared parts (shape, parts, stepping, flight)

Part of [ROADMAP.md](../ROADMAP.md). Read "Take a package" there, then "Area rules" here and
your package only. Started 2026-12-24 (decision 0830), when a game asked for every person and
animal it draws to be built from one library of small parts on one skeleton: per body a part
in each place, about two dozen shape numbers and a seed, worked out by the game from numbers
it owns. Thousands of different bodies of several kinds must cost about what thousands of
copies of one model cost today, and a body may be any stance from all fours to upright, with
or without wings, a tail or a second pair of legs. The packages keep the animation (ANI),
frame (FRM) and navigation (NAV) prefixes and their area rules; this page holds them because
those pages have no spare numbers. Decision numbers: 0831 to 0849 are set aside for these
packages and named on each one's `Decision numbers` line.

## Area rules

- The rules of [animation.md](animation.md), [frame.md](frame.md) and
  [navigation.md](navigation.md) hold: no new field on `CrowdDraw`, `Crowd`, `CrowdKind`,
  `Animator` or another existing component or resource saved in scenes; a hook-set field on
  `CrowdCopy` beside `up` (reflect ignore, never in scene files) is allowed, as ANI-12 does.
- **Mechanism, not meaning.** The engine draws, poses and moves bodies from values it is
  given: places, part names, shape channels, legs, a stance number. Kinds, traits, ancestry
  and abilities are the game's. No package names one, and no engine call takes a seed or
  "parents".
- **Looks out of the hash.** A body's parts and shape are presentation: never in
  `Crowd::state`, never read by a system that writes simulation. The game rebuilds them from
  its own numbers after a load. Where a body stands and moves (NAV-10, the row a body is on)
  is simulation and the same on every machine; poses follow ANI's rules (deterministic, on
  the tick).
- **Nothing changes for today's copies.** A copy with `body` 0 draws as today, through
  today's pipelines, at today's cost; its bake file reads as before.
- **One engine path, not a game hook.** Shaping is an engine feature driven by per-body
  values (decision 0830): the same numbers shape the GPU copy, the CPU character, IK,
  picking, shadows and image cards, which a game's WGSL vertex function could not give the
  CPU side. No `unsafe` in any package.
- **The frame.** 11.1 ms at 90 Hz in the headset with 500 people in a city or 5,000 on a
  world, plus about 2,000 animals in view. Each package states its cost on 4 cloud cores in a
  release build, render CPU on the software renderer, and what OWN-1 must time on hardware.

**Today** (main at a7de1f7). A game shader (decisions 0181, 0185) may give rigid and skinned
models a WGSL `vertex` function; crowd copies (`crowd.wgsl`) have none. A `CrowdCopy` has one
uniform `scale`; its instance is 60 bytes. The pose image holds a model-space 3x4 matrix per
joint per frame (decision 0466), so a bone cannot be lengthened in the vertex stage without
walking the hierarchy. One bake is one model; 10,000 copies cost 0.78 ms of render CPU, both
eyes (ANI-8). The renderer runs no compute pass. IK (`crates/engine-anim/src/ik.rs`) plants
feet that a clip already moves; nothing decides where or when a foot steps. Retargeting
(ANI-5) is offline per rig, unchecked on bodies far from human proportions. Crowd pipelines
are built on the first frame that has a crowd, and card pipelines when an atlas is first drawn
(`renderer/crowd.rs`), so a crowd that first appears in play is late (decision 0412 counts
it). Compiled pipelines are kept between runs by the driver's own cache only (decision 0422:
wgpu's disk cache needs an `unsafe` call and kept nothing on Vulkan). Cards cost about 16 MB
of atlas per bake (ANI-10). Crowd rows (`engine-nav/src/crowd.rs`) are on the ground: no row
leaves it.

## The design in one paragraph (decision 0830)

A **body bake** is one skeleton with every optional chain on it (wings, tail, extra legs), a
**local** pose image (rotation and translation per joint per frame, beside today's
model-space one), a **body surface** split into places, and a **part library**: meshes named
`place/variant`, skinned to the same skeleton. A **body record** (per body, in one storage
buffer) holds the shape values, the variant in each place and a mask of places shown as bare
surface. A copy names its body by index. Each frame a compute pass poses every near and mid
body copy: it blends the local poses it plays, applies the shape (lengths, girths, sizes per
bone group), runs the hierarchy and writes one joint palette per copy. A second pass expands
visible copies into part instances grouped by variant; parts draw with one indirect
multi-draw per pass and distance band. Because every part's edge is welded at bake time to
the body surface (same position, normal and skin weights), and every vertex goes through the
same palette and the same code, neighbouring parts meet exactly at any shape. A full
character (ANI-17) is the same body drawn with a palette the CPU writes from its `Animator`
and IK, so the swap shows no change.

## Order

ANI-13 first (everything shapes through it). ANI-15 needs no renderer and may run beside it.
ANI-14 after ANI-13; ANI-16 after ANI-13 and ANI-15; ANI-17 after ANI-14 and ANI-15; FRM-9
after ANI-14; ANI-18 after ANI-14. NAV-10 after NAV-8 and NAV-9 (crowd-lives.md), in their
lane. WLD-26 (plants whose copies differ) needs only WLD-17 and may run at any
time. ANI-13, ANI-14 and ANI-18 edit the crowd renderer (`renderer/crowd.rs`, `crowd.wgsl`):
they wait for ANI-12 to be merged and then run one at a time.

## ANI-13 Shape per copy

- Status (ANI-13): open; built 2026-12-24 (decisions 0831, 0832), its pull request follows ANI-12's
- Tier: Opus. Size: M. Wave: 2.
- Needs: ANI-8, ANI-12 (merged first: same files).
- Decision numbers: 0831, 0832.
- Touches: `crates/engine-anim/src/crowd.rs` (bake), `crates/engine-assets/src/crowd.rs`
  (bake file), `CrowdCopy` in `crates/engine-core/src/spatial.rs`, a new renderer file
  `renderer/bodies.rs` with one call from `renderer/crowd.rs`, a new `shaders/body.wgsl`,
  operations in `crates/engine-agent/src/anim.rs`.

**Why.** One bake shows one body: copies differ only in a uniform size.

**Build.**
1. Shape channels in the bake (decision 0831): up to 32, each named and listing bones, with
   a kind and a range (both ends above 0). Kinds: `length` scales a
   listed bone along its own axis (its vertices and the offsets of its children, not their
   scale), so listing a limb segment lengthens that segment; `girth` scales across the
   bone's axis, both cross axes or one named axis (flat parts), and
   moves its children's offsets with it so limbs stay on the surface, but is not passed to
   their scale; `size` is a uniform scale of the bone and all below it; `swell` pushes the
   bone group's vertices out along their normals by its value times a stated depth in metres
   (a layer of even depth, which girth cannot give); `turn` turns each listed bone about one
   stated local axis by an angle in its range (degrees, may include 0 and negative), on top
   of every clip sample and before IK, so it holds in every clip on copies and full
   characters alike. A byte maps to a scale range geometrically, so every step is the same
   share of the value (under 1.4 % on a range of 30 to 1) and a chain grown from a nub moves
   as smoothly as a full one; a `turn` byte maps linearly (under 0.3 degrees a step on a
   70-degree range). Declared in a
   `*.body.json` next to the model, with the upper-body joint mask (ANI-16) and the place
   groups (ANI-14); operation `anim_bake_body` writes the bake with today's pose image and a
   local one. Limits: 64 joints in a body bake, 32 channels.
2. Body records (decision 0832): resource `BodyTable` (runtime, never saved in scenes, never
   hashed), a body per index with one byte per channel, a stance (`u16`, 0 all legs carry to
   1 only the back pair, a field of the record and not a channel, read by the compute pass,
   ANI-16 and, through ANI-17, `AnimGait`), a variant byte per place and the place mask. Up
   to 65,535 bodies; the table is sized at load and grows in steps outside the frame. A write
   shows the next frame; a full character's gait (hashed, decision 0837) reads the record as
   it stood at the start of the tick, so every machine steps on the same values. Any number
   may be written per tick, and only changed records are sent to the GPU. Rust `set_body`, operation
   `body_set`, script `engine.bodySet(index, values)`. `CrowdCopy` gets `body: u32` (hook-set,
   0 none); the crowd module's draw hook passes a row's body as ANI-12 passes its look
   (`set_row_body`, operation `crowd_body`, script `engine.crowdBody`).
3. The compute pass: per body copy within `mid`, per joint, blend the clips it plays from the
   local image, scale by the channels, multiply down the hierarchy, write a palette row. The
   vertex stage reads its copy's palette instead of the shared image; normals use the
   palette's cofactor so girths shade right. Copies with `body` 0 skip both and draw as today.
4. Morph weights: measured, not built, unless the cost line holds with them: four per body,
   for a shape bones cannot make (a snout, a brow). Say which in 0831 with numbers.
5. Far copies use the far mesh with the palette of the nearest joint set (the bake keeps up to
   16 far joints); cards wait for ANI-18.

**Cost.** Instance grows by 4 bytes (the body index); a body record is 34 bytes plus one per place and one bit per place (about 200 bytes at 150
places), palettes are
GPU-written (48 bytes per joint per near or mid copy, about 3 MB for 1,000 copies of 64
joints). Compute cost per 1,000 copies stated; render CPU for 10,000 copies within ANI-8's
1 ms budget.

**Done when.** 1,000 copies of one bake show different limb lengths, girths and head sizes in
the same number of draws as today; reference images at the channels' extremes show no tear
or crease at the joints (largest normal jump across a joint stated); the added bytes per copy
and GPU time are stated; a scene of copies with `body` 0 gives today's reference images and
cost within noise.

## ANI-14 A body of many parts, drawn as one

- Status (ANI-14): open; part library, weld, one multi-draw, place groups, cuts, worn layers and reduced mid parts built 2026-12-24 (decisions 0833, 0834, 0835, 0847); `project_validate` check built; part instances as 4-byte copy indices built 2026-12-25 (0848: render CPU at 400 parts 16.9 to 5.0 ms); library atlas and up to four material slots built 2026-12-25 (0849); a coarser library for mid copies built 2026-12-28 (0993); package built, its GPU time on a real device not yet measured
- Tier: Opus. Size: L. Wave: 2.
- Needs: ANI-13.
- Decision numbers: 0833, 0834, 0835, 0847, 0848, 0849, 0993.
- Touches: `anim_bake_body` and its file, `renderer/bodies.rs`, `shaders/body.wgsl`,
  `crates/engine-assets/src/crowd.rs`, `engine_budgets`, `project_validate`.

**Why.** A body may have hundreds of parts. One copy per part is 100,000 copies for 500
bodies of 200 parts, and a draw per part is worse.

**Build.**
1. The part library (decision 0833): a folder of glTF meshes skinned to the bake's
   skeleton, each named `place/variant` (`variant` `none` is a cap that closes the place),
   and a body surface mesh with a place per vertex group. The bake welds each part's open
   edges to its place's edge on the surface: positions, normals, tangents and skin weights
   are copied from the surface, and weights blend into the part over a stated band. An edge
   further than a stated tolerance from the surface's is refused with an error naming the
   part. Adding a part is adding a file and baking again: no code.
2. Place groups: a place may be declared as a group of two or four smaller places; a body
   picks a variant for the whole group or one for each smaller place, and the weld uses the
   edge of whichever it picked. Limits: 512 places (and so groups' smaller places) per
   library, 255 variants per place.
3. Optional chains: every chain is on the skeleton; a body whose place on a chain is `none`
   draws no part on it and the chain's bones are not posed (saves compute).
   Cuts: a limb may end at any joint where the surface has a place edge across the chain.
   The joint's place takes a cap variant welded to that edge; places past it are `none`,
   their surface is masked, and their bones are not posed. The bake refuses a cap whose
   edge is not on a place edge across the chain.
   Layers: a part may be marked worn, on one of two layers over the body's own place
   (under and over). A worn thing is a set of worn parts, one per place it covers; a body
   that lacks a place (no tail, a cut limb) draws none of that place's pieces, so one worn
   thing fits every body plan, shaped by the same channels and palette. A worn part sits
   outside the surface by a stated clearance at the extreme shapes (checked at bake), and the
   surface under an over-layer part may be masked. The record grows by one byte per place
   per layer used. A rigid worn thing (a hat, a tool) is a worn part skinned wholly to one
   bone.
4. Drawing (decision 0834): a compute step turns visible body copies into part instances
   grouped by variant (counts, a prefix sum, a scatter in copy order, so the image is the
   same every run) and writes indirect draw arguments; each pass draws all near parts with
   one `multi_draw_indexed_indirect`, all mid parts with one more. One material for every
   part (one texture atlas per library, holding colour, normal, metal and roughness, so
   parts of wood, metal or bone need no material of their own). A library may name up to
   four material slots (another shader, such as see-through or glowing); each part names
   one, and each slot used adds one multi-draw per pass and band and a fixed set of
   pipelines (FRM-9).
5. Distance (decision 0835): near draws every chosen part; mid draws the parts the library
   marks large at a reduced mesh (edges locked while reducing, so they still meet) and the
   body surface for the rest; far draws the body surface alone, reduced. A copy changes band
   whole, never part by part, so mixed bands never meet. The place mask hides surface under
   drawn parts.

**Cost.** A table in the pull request: render CPU, GPU time, part instances and memory against
parts per body (25, 50, 100, 200, 400) at near, mid and far, for 1,000 copies; part instances
are 8 bytes, GPU-written.

**Done when.** 1,000 copies with different part choices and shapes draw in a stated small
number of draws (target: 3 per pass); reference images at the extreme shapes show no gap,
overlap or lighting seam at any join (largest position gap and normal jump along welded
edges stated, both zero on the software renderer); the table above; a part added to the
library shows after a bake with no code change; `project_validate` reports a part whose
edge does not meet the surface; a limb cut at each allowed joint, and a worn thing over bodies
with and without an optional chain, show no gap; changing a body's variants takes effect the
next frame with no frame over budget.

## ANI-15 Stepping for any stance

- Status (ANI-15): done 2026-12-24, PR 536, level slice
- Proof (ANI-15): `cargo test -p engine-anim --lib gait` (made 4-legged body, legs 0.35 and 1.2 m on a 0.8 m spine, stances 0 to 1: stand, walk, trot, turn, stop; planted feet move 0 mm, limbs over 0.10 m from the body axis, feet on the ground, pitch rising with stance); `--test gait` (knight on physics ground: same, snapshot resumes the stride); stability `knight-gait`; 100 knights 0.99 ms a tick (`--release --test gait timing`), budget `animation_gait_budgets` 2 ms; 0836, 0837; cloud Linux.
- Unchecked (ANI-15): a real four-legged or long-legged model (none in the repository; ANI-14's part library brings one); slopes and steps under a walking body; hardware timing.
- Tier: Opus. Size: M. Wave: 2.
- Needs: ANI-4.
- Decision numbers: 0836, 0837.
- Touches: a new file `gait.rs` beside `crates/engine-anim/src/ik.rs` (two lazy turns
  added), the animation module's registration and checks, the stability suite,
  `engine_budgets`, the skill `sproutyard-animate-model`.

**Why.** Feet are planted only where a clip puts them. A line of bodies goes from four legs to
two with every stance between, at any leg length, and nobody can make a clip per stance.

**Build.**
1. Component `AnimGait`: the legs (upper, lower and end bones) in pairs from front to back
   with a side each, the hips, the first spine bone, the model's forward, a stance from 0 (all
   legs carry) to 1 (only the back pair does), a weight and a ray probe. The speed is the
   entity's own motion.
2. The stepping (decision 0836): a gait chosen from the speed over leg length (Froude
   number; walk, trot, run, with a stated hysteresis); per gait a footfall pattern by pair
   and side; stride length and time in contact from speed and leg length, quickened so no
   planted foot is left beyond reach; a front pair's share of the weight, and so how long it
   touches, falling with stance; feet planted on the ground through the ray hook while in
   contact and swung on an arc while not; hips at a height from leg length and stance; spine
   pitch from stance; the body rolling into turns.
3. State (decision 0837): component `AnimGaitState` (gait, phase, speed, turn, each foot's
   planted point and swing), saved and hashed like `HandPoseState`.
4. Checked through `anim_pose` and the component operations on `AnimGaitState`; no new
   operation.

**Cost.** Per character per tick, stated; 100 characters within 1 ms on 4 cores.

**Done when.** One body walks, trots, turns and stops at five stances from 0 to 1, at the
shortest and longest legs tried (0.44 and 1.5 times the spine), with a stated largest foot
slide (target 2 cm) and no limb through the body (capsule check); the same state after a
snapshot (animation runs on one thread); a stability mode.

## ANI-16 Generated movement for crowd bodies

- Status (ANI-16): done 2027-01-01, PR 679, level slice
- Proof (ANI-16): `cargo test -p engine-anim --lib crowd` (legs 0.5 to 2 times, stances 0 to 1, level and sloped: planted feet move 0.35 mm a tick at most at a steady pace, while the gait changes up to 1.2 cm a tick upright and 2.6 cm on all fours, for about 20 ticks; ANI-15's full characters 0; a hand that follows the clip stays within 2 mm of its standing place at a walk); `-p engine-render --lib renderer::bodies` (GPU walk within 1 mm of the CPU's); `-p engine-nav --test crowd_walk` (rows step by the ground they cover, only with `CrowdGait` and a bake with legs, out of the hash); `--test animation walking` (`crowd-walk.png`, 500 knights); stability `crowd-walk`. CPU 500 rows +0.3 ms a tick, 5,000 rows +0.2 ms a tick and +0.3 ms a frame; one baked stance 247 KB; 0838; cloud Linux, lavapipe.
- Changed (ANI-16): legs are stepped in the compute pass from a closed form instead of 45 baked bands; the upper-body mask became `CrowdGait.arms` and the clip on the bones no leg moves.
- Unchecked (ANI-16): GPU time on hardware; a body with three pairs of legs; steps and stairs.
- Tier: Opus. Size: M. Wave: 2.
- Needs: ANI-13, ANI-15.
- Decision numbers: 0838.
- Touches: `anim_bake_body`, the compute pass in `renderer/bodies.rs`, the crowd module's
  draw hook.

**Why.** Crowd copies cannot run ANI-15 each: 5,000 would cost far more than a frame.

**Build.** At bake, ANI-15 runs on the bake's skeleton over a grid of bands (stance in five,
leg length in three) and gaits (stand, walk, trot, run, turn), each a looping cycle in the
local pose image (decision 0838). Bands: stance in five, back leg length over torso
length in three, front over back leg in three, from the channels; a body with a middle pair
of legs (a chain whose places are not `none`) gets a second band set with a three-pair
footfall. Per copy the compute pass blends the nearest bands by the record's stance and the
leg ratios and plays the gait at a phase rate from speed over the
body's own stride, so feet keep pace with the ground. Copies keep no feet state; the hip
height follows the ground under the copy.

Made clips at any stance: a clip may be baked at two or three stance bands (named
`clip@stance`, for example `hold@0` and `hold@1`) and is played by its plain name; the
compute pass blends the two nearest bands by the record's stance, as it blends gaits. A copy
may play one clip on the bake's upper-body mask over its gait band (holding something), blended
in the local pose before the shape is applied.

**Cost.** Pose image bytes per bake; compute for 500 and 5,000 copies of mixed stances.

**Done when.** 500 copies of mixed stances and leg lengths walk, trot and stop at a stated
cost; their largest foot slide is stated against ANI-15's on the same body.

## ANI-17 The same body up close, with parts that can be touched

- Status (ANI-17): done 2027-01-01, PR @PR@, level slice
- Proof (ANI-17): `cargo test -p engine-anim --test body` (copy to character over nine bodies: a vertex moves 0.14 mm at most at the swap, 1.3 mm in the time after; reach 0.01 mm, look 0.001 degrees on bodies at the ends of their channels; clips at two stances; a clip taking arms or body; 400 rays); `-p engine-anim --lib crowd` (pegs, a leg gone, a hop: characters slide 0, copies 0.49 mm a tick at a steady pace); `-p engine-agent --test body_character` (pictures of five bodies, 4 of 147,456 pixels apart at most; a held part; the operations and the script calls); cost `engine_budgets::body_character_budgets`; 0839, 0840, 0846; cloud Linux, lavapipe.
- Changed (ANI-17): the character is drawn as one more near copy of its crowd; the renderer's comparison is copy against character, not a stored picture; pegs and missing legs on copies come from the same plan as on characters, not from baked sets; a peg's knee bends (no stiff knee).
- Unchecked (ANI-17): GPU time on hardware; picking by a hand in a headset.
- Tier: Opus. Size: M. Wave: 2.
- Needs: ANI-14, ANI-15.
- Decision numbers: 0839, 0840, 0846.
- Touches: `crates/engine-anim/src/crowd.rs` (the swap), a new component beside `Animator`,
  `renderer/bodies.rs`, `ik.rs` (read), operations, script typings.

**Why.** Near the player a copy becomes a full character with IK. It must keep its parts and
shape, and the game lets a player hold a body, pick a part, ease it out and reshape it.

**Build.**
1. Component `BodyCharacter { bake, body }` on an `Animator` entity (decision 0839): the shape
   is applied to the rig's bone lengths before sampling, so `Animator`, `AnimIk` and
   `AnimGait` work on the stretched body; the renderer draws it through ANI-14's path with a
   palette the CPU writes. The crowd swap (ANI-8) carries `body` over.
2. Stance and leg lengths flow one way: the record's stance is written to `AnimGait` each
   tick and its legs measured on the stretched rig, so copy and character step alike. A
   made clip baked at stance bands plays the same on the character (`Animator` weights from
   the stance). `AnimGait` gains a fade (0 to 1) so a clip can take the body over (lying
   down, flying) and a per-pair release so a clip or a reach owns a
   front pair (holding) while the back legs keep stepping.
3. Legs that differ (decision 0846): each `AnimGait` leg is whole, short (a peg: a stated
   contact point and length in place of the end bone, a stiff knee if asked) or gone. A gone
   leg is not stepped; the footfall pattern is shared among the legs left, the body shifts
   over them and leans less into turns. A short leg keeps the body level by the hips and
   takes shorter contact while its pair takes longer (a limp). One leg left in its pair on
   an upright body hops. The game writes leg states at the tick, from the record's cut and
   variant, so the hashed gait state is the same on every machine. Crowd copies (ANI-16) get
   baked band sets for a short or gone leg, made only for the cases a bake asks for (by
   pair and kind, one side each): a copy with the case on the other side plays the set
   mirrored, its left and right joints swapped and the turns reflected across the body's
   middle plane while the compute pass reads them (no extra bytes, a few operations per
   joint). Mirroring needs a skeleton whose rest pose is the same on both sides within a
   stated tolerance and a left and right joint pairing (by a naming rule or listed in the
   body file); the bake checks both. Bytes per set stated.
4. Parts by place (decision 0840): Rust `body_part_at(ray)`, operation `body_pick`, script
   `engine.bodyPick`: the place and variant under a ray or a point, from posed capsules per
   part and then its triangles. Per body up to 16 parts eased along their normal and marked
   (an outline value), and the surface under an eased part shown. The eased set is looks
   only: it may change every frame (a hand moving over a body) and shows that frame; an
   eased part moves after posing and shaping, so it follows both. Picking and easing are on
   full characters; a copy the player reaches for is swapped up first. A shape value or part set
   while held shows the next frame.

**Cost.** 100 full bodies with IK and gait: tick and render cost stated.

**Done when.** A copy and its full character match in a reference image at the swap at the
extreme shapes (largest vertex difference stated); reach, look and foot IK tests pass on a
stretched body; the stepping tests of ANI-15 pass at the extreme leg ratios the channels allow
(slide and clearance stated); a clip at stance bands and an upper-body clip over walking shown; a body with a peg leg, and one with a leg gone, walks and stops with a
stated largest slide (one-legged hop on an upright body included); a ray returns the part by place; a changed shape shows the next frame; the
cost of 100 full bodies is stated.

## FRM-9 No hitch when bodies first come into view

- Status (FRM-9): open
- Tier: Sonnet. Size: S. Wave: 2.
- Needs: ANI-14.
- Decision numbers: 0841.
- Touches: `crates/engine-render/src/renderer/warm.rs`, `renderer/crowd.rs` (one call),
  `renderer/bodies.rs`, `crates/engine-render/tests/warm_up.rs`.

**Why.** With one material for every body, part and shape combinations are data: a scene of
bodies needs a fixed set of pipelines (lit near, lit mid and surface per target, shadow,
depth, the two compute passes, card and atlas), not one per combination. Today the crowd
pipelines are made on the first frame with a crowd, and card pipelines when an atlas is
first drawn, so a crowd that appears later costs a late frame.

**Build.** `warm.rs` foresees crowd, body and card pipelines while any `CrowdDraw` or body bake
is loaded, before it is drawn; body buffers are sized at load from the library and a stated
copy count, and grow only in steps outside the frame. Decision 0841 answers whether a disk
cache is needed again with numbers (0422 stands unless they say otherwise).

**Done when.** A test that brings a part and shape combination never drawn before into view
shows zero late pipelines and no frame over a stated budget, on a first run and a second run
(the driver's cache warm); the fixed pipeline count is stated, per material slot used; a body
whose variants and cuts change every frame for 600 frames shows no late frame.

## ANI-18 Far bodies as cards of a few classes

- Status (ANI-18): open
- Tier: Opus. Size: M. Wave: 2.
- Needs: ANI-14, ANI-10, ANI-12.
- Decision numbers: 0842.
- Touches: `renderer/crowd_atlas.rs`, `shaders/crowd_card.wgsl`, `anim_bake_body`,
  `crates/engine-assets/src/crowd.rs` (`card_atlas`).

**Why.** An atlas per body is 16 MB; thousands of bodies cannot have one each.

**Build** (decision 0842). A body bake names up to eight class bodies (records, for example
low and long, low and short, half upright, upright). Each gets one card atlas at a stated
smaller size, 64 MB for all classes at most. A class may hold only some clips (a class with
only flight clips), and a far copy takes the class nearest its shape among those that
hold the clip it plays. Past `mid` a body copy shows the card of the class nearest its shape values,
stretched by its own height and length channels and coloured by its tint and ANI-12's
second colour; the mid-to-card fade of ANI-10 stays.

**Cost.** Atlas bytes per class and in all; render CPU for 5,000 far body copies.

**Done when.** 5,000 far bodies of mixed shapes draw at a stated cost and memory; the mid
edge's largest step (as ANI-10 measures it) is stated against ANI-10's 1.1 %.

## NAV-10 Rows that leave the ground

- Status (NAV-10): open
- Tier: Opus. Size: M. Wave: 2.
- Needs: NAV-8, NAV-9 (same file, one thread at a time), PHY-15 (round crowds).
- Decision numbers: 0843, 0844.
- Touches: `crates/engine-nav/src/crowd.rs` and a new file beside it, `CrowdAccess`,
  `crates/engine-agent/src/crowd.rs`, the script host and typings, `engine_budgets`, the
  stability suite.

**Why.** Rows walk only. A game's rows may hop, glide, fly at a height and land, on flat and
round worlds.

**Build.**
1. A row's air state (decision 0843), kept like NAV-8's own target: a flag in its status
   number and, for rows in the air, a height above the ground along up (radial on round
   worlds) and a vertical speed, written into `Crowd::state` only for such rows.
2. Optional component `CrowdFlight` beside a `Crowd`: per kind, cruise height, climb and sink
   rates, glide ratio, hop speed, turn rate. Calls: `crowd_fly` (take off toward a goal or an
   own target), `crowd_hop`, `crowd_land` (at the nearest open cell to a point).
3. Flying (decision 0844): straight toward the target over the ground the row reads ahead
   (the ground seam), climbing to keep its height; band 0 rows keep apart in three dimensions;
   band 1 and far rows fly without avoidance; landing finds an open cell and the row walks on.
   Same results on 1 and 4 threads.
4. Drawing: the draw hook tilts `up` for climb and bank, and plays the kind's fly, glide and
   land clips.

**Cost.** A flock of 500 flying, and 5,000 far rows flying, per tick, stated within 1 ms.

**Done when.** A flock of 500 takes off, flies between two places and lands, on flat and
round ground, at a stated cost; the same hash on 1 and 4 threads and after a snapshot taken
in flight; a crowd with no `CrowdFlight` keeps its pinned hashes; a stability mode.

**Later, not planned now.** A game's own WGSL vertex function on crowd copies and body parts,
reading the body record as laid out here; cloth and feathers that move on their own.

## WLD-26 Plants whose copies differ

- Status (WLD-26): open
- Tier: Opus. Size: M. Wave: 2.
- Needs: WLD-17.
- Decision numbers: 0845.
- Touches: `crates/engine-scatter/src/state.rs` and `copies.rs` (a look per row, its save),
  the scatter draw hook in `crates/engine-scatter/src/lib.rs`, `BulkDraw` in
  `crates/engine-core/src/spatial.rs` (one optional list), the standard and sway shaders'
  instance input, `ScatterAccess`, operations and script typings.

**Why.** A scatter row has a size set when it is planted and two numbers the game keeps, but
nothing it draws comes from them after planting: one stage shows one model, every copy the
same colour. A game whose plants inherit traits needs each copy's size, colour and a little
of its shape to show, without a model per variety. Plants have no skeleton, so ANI-13's body
table does not fit; crowd looks (ANI-12) are on crowd copies, not scatter rows.

**Build** (decision 0845).
1. A look per row: height scale, width scale (both on the copy's transform, so they cost
   nothing to draw), a tint (four bytes, multiplied into the base colour) and two shape
   values (bytes). Rust and `ScatterAccess` `set_look`, operation `scatter_look`, script
   `engine.scatterLook`, a filter form as `set_stage` has. Looks are saved with the rows, so a
   load shows them without the game setting them again, and are left out of the state hash
   (presentation, as ANI-12's looks).
2. Drawing: `BulkDraw` gets one optional per-copy tint list that the standard shader reads
   (any bulk draw may use it; empty draws as today). The two shape values go to the sway
   shader as a bend and a lean of the top (the item names how far each may go), and to a
   game shader that a stage may name, as its per-copy value (decision 0402), for anything
   else.
3. Rows without a look draw as today, at today's cost.

**Cost.** Bytes per row and per drawn copy; the draw hook's time for 100,000 copies with and
without looks; render CPU unchanged within noise.

**Done when.** 10,000 copies of one stage show different heights, widths, tints and bends in
the same number of draws as today; a save and load keeps them; the scene hash does not change
when only looks change; a scatter without looks gives today's reference images.

This package is not about bodies; it is here because it came with them and this page had
spare numbers. It shares no files with the body packages and may run at any time.
