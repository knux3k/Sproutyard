# Roadmap: animation (ANI)

Part of [ROADMAP.md](../ROADMAP.md). Read "Take a package" there, then "Area rules" here and
your package only. Decision numbers for this area: 0450 to 0469 (spare: none; 0468 went to PHY-13).

## Area rules

- Animation advances on the tick in `Stage::Effects` (`animate` in
  `crates/engine-anim/src/lib.rs`) and is deterministic: sampling and blending are pure
  functions (decision 0028), math is `+ - * /` and `libm`. A pose at a tick is the same on
  every machine, so `anim_pose` numbers can be pinned in tests.
- `Animator`, `BlendSpaces` and `AnimOverlays` keep their fields. New behaviour is a new
  optional component; a model without it animates as today.
- Proofs are numbers first (`anim_pose` at given ticks), then one reference image. The
  generated test rig `examples/assets/puppet.glb` stays the unit-test rig; packages that
  claim "works on real characters" use the character from ANI-1.
- Anything that reads files (graphs, event lists, timelines) is validated at load with
  stable error codes that name the file, and is covered by `project_validate`.
- Rigs live in `crates/engine-assets/src/rig.rs` (`Rig`, `Skin`, clips); skinned drawing in
  `crates/engine-render/src/skinning.rs`.

## ANI-1 A real rigged character as the proof

- Status (ANI-1): done 2026-12-03, PR 171, level usable, FBX route pending
- Proof (ANI-1): `cargo test -p engine-cli --test animation knight` (clips, 5 bones at ticks 0/30/90, vertex bounds, hash, image) on the software GPU; decision 0450.
- Unchecked (ANI-1): hardware GPU, a paid-tool rig, a real FBX rig, morphs on a real character.
- Tier: Sonnet. Size: M. Wave: 1.
- Needs: none. Unlocks: honest proof for every other package here.
- Decisions: 0450.
- Touches: `examples/assets/` (one model and its licence line), tests in
  `crates/engine-cli/tests/animation.rs`, a new example scene.

**Why.** UNVERIFIED.md says skinned and morphed characters, blend spaces and overlays were
only ever checked on a generated puppet. Nobody knows yet whether a normal game character
works.

**Build.** Take one CC0 humanoid with a skeleton and several clips (idle, walk, run, jump)
from the assets pool with `pool_fetch`, record its source and licence in
`examples/assets/LICENSE.md`, and keep the file small (under 2 MB). Add an example scene
with a blend space by speed and an upper-body overlay, its stability mode and reference
image. Convert one clip set through the FBX path too if the source offers FBX.

**Done when.** `anim_clips` lists the expected clips; `anim_pose` for five named bones is
pinned at three ticks; the reference image shows a correct skinned pose (no exploded or
collapsed mesh: check vertex bounds in a test); the UNVERIFIED lines are narrowed to what
is still unchecked (hardware GPU, a rig from a paid tool).

## ANI-2 Animation graphs

- Status (ANI-2): done 2026-12-06, PR 235, level usable
- Proof (ANI-2): PRs 230 and 235. `cargo test -p engine-cli --test animation graph parameters` (knight states per tick, 6 transitions, hash, snapshot and save mid-fade, missing clip refused, check warnings); `--test kits` (kit `locomotion`, 2 scenarios with image); `engine_budgets animation_graph` (500 knights 9.2 ms, graph 0.8 ms); decisions 0451-0453; cloud Linux, lavapipe.
- Unchecked (ANI-2): hardware GPU; a model other than the knight; graph hot reload in a window; Windows (CI only).
- Tier: Opus. Size: L. Wave: 1.
- Needs: ANI-1; SCR-1 merged (script files).
- Decisions: 0451, 0452, 0453.
- Touches: the animation crate (new files), script prelude and typings,
  `crates/engine-agent/src/anim.rs`.

**Why.** Today a script must say which clip plays, when to fade, and when a jump ends. Every
character repeats that logic, and it is the most common source of animation bugs. The
porting table lists animator parameters and state machines as gaps.

**Build.**
1. File `*.animgraph.json` (`format: "marionette.animgraph"`, version 1): parameters
   (number, boolean, trigger); states (a clip or a blend space, speed, loop); transitions
   (conditions on parameters, an optional exit time, a fade), including from any state;
   layers that map to masked or additive overlays.
2. Components `AnimGraph { file }`, `AnimParams { values }` and an engine-written
   `AnimGraphState` (current state per layer, transition progress), all hashed and saved.
   The graph drives the existing `Animator` layers; it does not replace them.
3. Scripts: `entity.setParam(name, value)`, `entity.trigger(name)`, `entity.animState()`.
   Operations: `anim_graph_check` (states name real clips, no unreachable state, no
   transition that can never fire), `anim_graph_state`.
4. Rules for ties and order are written down: transitions are tested in file order, at
   most one per layer per tick.

**Done when.** The ANI-1 character runs idle, walk, run, jump, fall and land from
parameters alone in a scenario test with pinned states per tick; save and restore
mid-transition continue identically; a graph with a missing clip is refused with the file
and state named; a budget test covers 500 graph-driven characters; a locomotion graph ships
as a kit (AI-5); skill `sproutyard-animate-model` updated.

## ANI-3 Clip events and root motion

- Status (ANI-3): done 2026-12-10, PR 337, level usable
- Proof (ANI-3): `cargo test -p engine-cli --test animation stride footsteps clip_events root_motion missing_root_bone` (12 m over ten loops within 1 cm at speeds 1, 2, -1, hips over the entity, knight footsteps pinned at speeds 0.5, 1, 2, blend space weights, save and restore before delivery, MoveIntent, refusals, `puppet-stride.png`); `-p engine-anim --lib events root_motion`; stability `puppet-stride` long; 0454, 0455; cloud Linux, lavapipe.
- Unchecked (ANI-3): hardware GPU; root motion on a bought or scanned clip (the knight's clips stay in place); turning from the root bone; a MoveIntent walk under a physics capsule; Windows (CI only).
- Tier: Opus. Size: M. Wave: 2.
- Needs: ANI-2.
- Decisions: 0454, 0455.
- Touches: the animation crate; reads `MoveIntent` from core.

**Build.**
1. Events: named marks at clip times, in the graph file or a sidecar per model. When
   playback passes a mark, the engine logs an event and messages the entity's script
   (`onAnimEvent`). Marks fire exactly once per pass, also when a tick steps over them, when
   looping, and when playing backwards.
2. Root motion: new optional component `RootMotion { bone, mode }`. The root bone's movement
   per tick moves the entity (through `MoveIntent` for characters, or the `Transform`), and
   the mesh stays in place.

**Done when.** A footstep event lands on pinned ticks for three playback speeds; a walk
clip with root motion covers the clip's own distance within 1 cm over ten loops; hashes are
stable across save and restore.

## ANI-4 Reaching and looking: inverse kinematics

- Status (ANI-4): done 2026-12-07, PR 260, level usable
- Proof (ANI-4): `cargo test -p engine-anim --lib ik` (8: reach 1 mm, straight limb, pole side, 45 degree cone, FABRIK, weight, feet and hips on a fake floor, refusals); `--test animation knight_ik` (hand within 1 cm at 4 ticks, straight arm, head stops at 60 degrees, feet on slope and step within 5 mm, hash, `anim.ik_chain`, `knight-ik.png`); stability `knight-ik` long; `engine_budgets animation_ik` (100 knights 1.2 ms, chains 0.65 ms); 0456, 0457; cloud Linux, lavapipe.
- Unchecked (ANI-4): hardware GPU; a model other than the knight and puppet; feet on the load pose before physics steps (they keep the clip); joint limits on Reach and Chain (none yet); Windows (CI only).
- Tier: Opus. Size: M. Wave: 2.
- Needs: ANI-1.
- Decisions: 0456, 0457.
- Touches: `crates/engine-anim/src/blend.rs` (after overlays), a new file.

**Build.** New optional component `AnimIk { chains }` applied after overlays: two-bone
chains (a hand to a target, a foot to the ground), look-at with angle limits (head, eyes),
and longer chains (tails, tentacles). A foot-placement helper probes the ground through the
ray hook in core. Targets are entities or points.

**Done when.** `anim_pose` shows a hand within 1 cm of a reachable target and a straight arm
toward an unreachable one; feet rest on a slope and on steps in a reference image; limits
are respected in a pinned test; cost for 100 characters recorded.

## ANI-5 Retargeting and a shared clip library

- Status (ANI-5): done 2026-12-13, PR 443, level usable
- Proof (ANI-5): `cargo test -p engine-anim --test retarget` (names on three rigs, same skeleton same motion, longer body keeps feet); `-p engine-cli --test retarget` (library onto pool minion, puppet and a mock-generated rigged model: pinned bytes, slide 3 cm at most, cached rerun, stale on a new library; pinned poses keep elbows and feet on their side and out of the body; kit locomotion graph on all three; refusals; ref `retarget.png`); pool `humanoid-clips`; 0458-0460; cloud Linux, lavapipe.
- Unchecked (ANI-5): hardware GPU; a real provider's rig (Tripo rigging not wired, mock only); bodies far from human proportions; finger bones.
- Tier: Opus. Size: L. Wave: 2.
- Needs: ANI-1, ANI-2; AST-9 for rigging generated models.
- Decisions: 0458, 0459, 0460.
- Touches: `crates/engine-anim` (humanoid, retarget), `crates/engine-assets/src/glb_clips.rs`,
  operations `anim_humanoid` and `anim_retarget`, the generation recipes (`model.clips`).

**Why.** This is where an AI-first engine can be clearly better than a hand-first one: a
prompt becomes a character that walks, runs and jumps, with no animator. It needs clips that
fit any humanoid.

**Build.**
1. A humanoid description: which bones are hips, spine, head, arms, legs, hands, feet;
   found by name patterns and checked by shape, with a file to correct it.
2. Operation `anim_retarget`: copies clips from a source skeleton to a target one (rest
   pose differences, limb length, root motion scale) and writes them into the target model
   offline. Deterministic bytes.
3. A small CC0 clip library in the assets pool (locomotion, jump, fall, land, hit, die,
   wave, sit, carry), tagged for `asset_search`.
4. The generation flow: a rigged generated model receives the library by one recipe step.

**Done when.** Clips from the library play on two different CC0 characters and on a
generated, rigged model without feet sliding more than a stated tolerance and without limbs
crossing the body in pinned poses; the kit's locomotion graph works on all three.

## ANI-6 Ragdolls and springy bones

- Status (ANI-6): done 2026-12-13, PR 433, level usable
- Proof (ANI-6): `cargo test -p engine-anim --test ragdoll` (knight down stairs: unjoined limbs overlap 1.6 mm at most, still by tick 310, same twice; blend back takes 0.5 s, then equals a plain knight; springs same twice); `-p engine-cli --test ragdoll` (recipe, hash at 300, all asleep, refusals, ref `knight-ragdoll.png`); `-p engine-physics --test full_physics` (cone swing, twist, held body); stability `knight-ragdoll`; `engine_budgets animation_ragdoll_budgets`; 0461, 0462; cloud Linux, lavapipe.
- Unchecked (ANI-6): hardware GPU; humanoids beyond knight and puppet; getting up; springs touching the body; a scene file saved mid-fall (joint zeros from that pose).
- Tier: Opus. Size: M. Wave: 3.
- Needs: ANI-1, PHY-4 (child colliders).
- Decisions: 0461, 0462.
- Touches: the animation and physics crates.

**Today.** `JointKind::Ball` turns freely; there is no cone limit, so a limb can fold
through itself.

**Build.** A new `JointKind` for a ball joint with swing and twist limits; operation
`ragdoll_build` that makes bodies, colliders and joints for a humanoid; new optional
component `Ragdoll { blend }` to hand a character from animation to physics and back
(falls, hits); `SpringBones` for hair, tails and antennae as a pose step with its state in
a component.

**Done when.** A character dropped down stairs comes to rest without limbs passing through
each other, the same way in two runs; blending back to animation takes the set time;
budget for 20 ragdolls recorded.

## ANI-7 Timelines: cutscenes and scripted sequences

- Status (ANI-7): done 2026-12-12, PR 404, level usable
- Proof (ANI-7): `cargo test -p engine-cli --test timeline` (20 s `timeline-intro`: same hashes twice and pinned at 4 ticks; save at tick 600 restored into another world plays on the same; skip at tick 300 ends with play-through content hash 665cee7e; each key fires once; refusals with pointers; `timeline_shots` same sheet twice, ref `timeline-intro.png`); `-p engine-timeline`; stability `timeline-intro` 18,000 ticks p99 0.07 ms release; 0463, 0464; cloud Linux, lavapipe.
- Unchecked (ANI-7): a real window (cuts under frame blending, captions at window size), hardware GPU, sounds heard; per-language captions; script calls beyond setting `Timeline` fields.
- Tier: Opus. Size: M. Wave: 2.
- Needs: CORE-7, FRM-3 (camera choice), WLD-2 (paths) for camera rails; AUD-3 for sound cues.
- Decisions: 0463, 0464.
- Touches: a new crate `sproutyard-timeline` (module), agent operations.

**Why.** Intros, endings, boss entrances and tutorials are sequences over time across many
entities. Scripts can do it with timers, but nobody can read or check the result.

**Build.** File `*.timeline.json`: tracks of clips on entities, moves along paths, camera
cuts and blends, sound cues, events, captions, tweens and turning entities on and off.
Component `Timeline { file, playing, time, skippable }`. Operations `timeline_check`
(targets exist, clips exist) and `timeline_shots` (screenshots at listed times, so an agent
can review a cutscene as a contact sheet without watching it).

**Done when.** A 20-second example plays identically in two runs and after a save in the
middle; skipping lands on the same end state as playing through (pinned hash);
`timeline_shots` output is deterministic; a skill explains the file.

## ANI-8 Many characters from baked poses

- Status (ANI-8): done 2026-12-07, PR 270, level usable
- Proof (ANI-8): `--test crowd -p engine-anim` (bake matches `knight.crowd`; swap jump 1.8 cm, 2 cm limit; 17 cm for two blended clips, 20 cm); `--test animation crowd` (5: op, `knight-crowd.png`, near/mid/far references, no copies = same image); stability `knight-crowd`; `engine_budgets crowd_draw` (10,000 copies, both eyes, 0.78 ms, budget 1 ms); 0465, 0466; cloud Linux, lavapipe.
- Unchecked (ANI-8): hardware GPU and headset; models other than the knight; far image cards (moved to ANI-10, far copies use the far mesh); Windows (CI only).
- Tier: Opus. Size: M. Wave: 2.
- Needs: ANI-1. Unlocks: drawing for NAV-5.
- Decisions: 0465, 0466.
- Touches: the animation crate (a bake step), a bulk draw hook beside `BulkDrawHooks` in
  `crates/engine-core/src/spatial.rs`, a renderer file of its own.

**Today.** Every animated character is skinned on its own: 500 cost 9.2 ms a tick (ANI-2).

**Build.** Operation `anim_bake_crowd`: a model's clips sampled into a pose image, with
two reduced meshes. Component `CrowdDraw` on a `Crowd` (or a list of copies from game
code): each copy has a clip, a phase and a tint; the vertex stage reads the pose image, so
the CPU does no skinning. Near copies blend two clips; mid copies play one; far copies are
a flat card. The step from a baked copy to a full character (ANI-2) is a cross-fade.
Presentation only: nothing here enters the state hash.

**Cost.** 10,000 copies: 1 ms of render CPU, both eyes; no tick cost.

**Done when.** 10,000 copies of the test character meet the line above on the software
renderer's scale; reference images at the three distances; one copy swapped for a full
character without a jump of more than a stated distance; absent component changes nothing.

## ANI-9 Hand poses and reacting bodies

- Status (ANI-9): done 2026-12-10, PR 351, level usable, OWN-3 pending
- Proof (ANI-9): `cargo test -p engine-cli --test hand_poses` (fingers outside a ball and a handle collider, tips within 12 mm; flinch 25 deg easing `(1-t/0.5s)^2` on pinned ticks, calm pose from tick 31; hash after a save; image `hand-poses.png`); scene hash 1cb7b0b5; budget `animation_hand_pose_budgets`: 2 hands 0.1 ms, 100 reacting knights 0.69 ms; software GPU, 4 cloud cores; decision 0467.
- Unchecked (ANI-9): headset feel of finger poses, hardware GPU, a real hand rig, `XrHand` (offers no `HandReader` yet).
- Tier: Opus. Size: M. Wave: 2.
- Needs: ANI-2, ANI-4; INP-6 for grip states.
- Decisions: 0467.
- Touches: the animation crate (new file, after `AnimIk`).

**Build.**
1. `HandPose { open, fist, point, pinch, grips }`: a hand model's fingers blended from
   named poses by the hand's state (INP-6: idle, pointing, near something, holding) and by
   a grip shape the held object names, with fingers stopped where they meet its collider.
   Works for a tracked hand, a pad and a mouse-driven hand alike.
2. `AnimReact` layers on any character: lean into acceleration, a flinch away from a
   point with decay, look toward a point of interest, breathing. Each is an additive
   layer driven by `AnimParams`, so a graph or a script sets them.

**Cost.** A hand 0.05 ms; a reacting character 0.02 ms over its graph.

**Done when.** `anim_pose` shows fingers closed round a ball and round a handle without
passing through either; a flinch decays in the set time on pinned ticks; hashes hold
across a save; cost for 2 hands and 100 characters recorded.

## ANI-10 Image cards for far crowds

- Status (ANI-10): done 2026-12-13, PR 428, level usable, OWN-1 pending
- Proof (ANI-10): `--test animation` (cards against far meshes 6.9 % of pixels, mean 2.7, `knight-crowd-cards.png`; mid edge moved past one copy: largest step 1.1 % of 13.5 %; knight atlas 768 cells of 64x40, 15.7 MB, in `anim_bake_crowd`'s `cards`); `engine_budgets crowd_card_budgets` (100,000 cards, one draw, 4.84 ms render CPU, both eyes, budget 6.5); decision 0469; cloud Linux, lavapipe.
- Unchecked (ANI-10): GPU time of 100,000 cards on a mid-range card (2 ms target); headset; Windows (CI only); cameras high above a far crowd (cells are side views).
- Tier: Opus. Size: M. Wave: 3.
- Needs: ANI-8. Unlocks: crowds of 100,000 that stay cheap on the GPU.
- Decisions: 0469.
- Touches: `crates/engine-render/src/renderer/crowd.rs` and `shaders/crowd.wgsl` (ANI-8's
  files), a new renderer file for the atlas step.

**Today.** ANI-8 draws far copies with a reduced mesh (12 % of the triangles by default, 840
for the knight). Its package text asked for a flat card; a mesh squeezed flat saves nothing
(decision 0466), so the card moved here.

**Build.** When a crowd bake is first drawn, the renderer draws its model into an atlas: a
few directions round the copy times a few frames per clip, small cells, with depth and normal
so cards light like the mesh. Far copies become two triangles that pick the cell nearest
their direction to the camera and their clip time, cross-faded at the mid edge.

**Cost.** 100,000 far copies: under 2 ms of GPU on a mid-range card; atlas under 16 MB.

**Done when.** A reference image of a far crowd as cards against the same crowd as far
meshes differs little; the edge between mid and far does not pop on pinned frames; the
atlas size is stated per bake.

**Later, not planned now.** Clip compression, mouth shapes from speech, skeletal animation for 2D sprites.
