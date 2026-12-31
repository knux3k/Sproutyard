# Roadmap: platforms and headsets (PLT, XR)

Part of [ROADMAP.md](../ROADMAP.md). Read "Take a package" there, then "Area rules" here and
your package only. Decision numbers: PLT 0585 to 0599 (spare 0599; 0596 to 0598 are lent to
REN-15 and REN-16); XR 0600 to 0609 (no spare: 0605 to 0609 are lent to WLD-15, PHY-15 and
INP-7). Both by decision 0334.

## Area rules

- A platform is supported when CI builds it, the test suite passes on it, the drift hash
  and the proof games' hashes are equal to the other platforms', and the stability suite
  runs on it. "It compiled" is not support. Until then the package's `Unchecked` line says
  what is missing.
- Platform code sits behind the existing seams: `crates/engine-host/src/` (processes,
  files, machine), the window and GPU set-up in `crates/engine-render/src/`, audio
  devices in the audio player, pads in the gamepad crate, packaging in
  `crates/engine-package/src/`. Game code and scene data never branch on the platform.
- Calling an operating system or a C library needs `unsafe`, and every new use needs the
  owner's review first (CODE-RULES.md, `UNSAFE_ALLOWED` in
  `crates/engine-cli/tests/repo_hygiene.rs`). Packages below say where that is likely.
  Prefer a safe crate that already wraps the call.
- Signing, store accounts, paid CI minutes and devices are the owner's
  ([owner.md](owner.md)). Prepare everything up to that line and stop.
- VR is never required (RULES.md rule 6): the headset packages stay optional features.

## PLT-1 macOS

- Status (PLT-1): open
- Tier: Opus. Size: M. Wave: 3.
- Needs: owner's review for any new `unsafe`; an owner decision on CI cost if the
  repository's plan charges for macOS runners.
- Decisions: 0585, 0586.
- Touches: `crates/engine-host/src/child.rs`, `crates/engine-host/src/machine.rs`,
  `.github/workflows/ci.yml`, the package crate.

**Today.** ENVIRONMENT.md says macOS "is not a target but may work". The host crate has
Linux and Windows code for child processes and machine queries and a fallback for anything
else, so the crash rules (no orphaned children) are not met there. No CI job, no package
target, never run.

**Build.** Child process groups and machine queries for macOS; a CI job that builds, tests
and runs the fast stability suite on the Metal backend; a package target that produces an
application bundle for Apple silicon (and Intel if cheap); the first-five-minutes commands
of START-HERE.md verified there. Signing and notarising are SHP-4.

**Done when.** The CI job is green including GPU tests; the drift hash and proof hashes
equal the other platforms'; a packaged proof game starts in the CI runner's smoke test;
ENVIRONMENT.md and PACKAGING.md list the platform; what was never seen on a real screen is
in the `Unchecked` line.

## PLT-2 The web

- Status (PLT-2): done 2026-12-16, PR 478, level usable
- Proof (PLT-2): `cargo test -p engine-web --test native` and `--test browser` (CI job `web`): drift, scripted example, Cloudstep and Lantern Keeper hashes equal native in headless Chromium; Cloudstep drawn through WebGPU within reference tolerance of native, keys reach its actions, a sound plays; a `web` package of Cloudstep plays from its folder (module 6.7 MB gzipped, ready ~0.6 s); the swarm example's job TypeScript runs in the browser's WebAssembly to its native hash (`--test native` pins it); a scene that saves and loads gives the native hash with saves in memory, equal to saves on disk, and a page's save is back from IndexedDB after a reload (`saves_outlive_the_page`). Linux x86-64, SwiftShader/lavapipe. Stages: spike and stage one PR 462, two PR 466, three PR 469, parts `jobs` and `saves` PR 478. Decisions 0587-0590, 0759, 0755, WEB.md.
- Unchecked (PLT-2): a real GPU, Firefox, Safari, phones; camera layouts and shots in a page; browser storage eviction; a job time limit in a page (none).
- Tier: Opus. Size: L (three stages, each its own pull request). Wave: 3.
- Needs: AST-12 (file layer and packs); TLS-12 (determinism matrix).
- Decisions: 0587, 0588, 0589, 0590.
- Touches: most runtime crates through cargo features; a new package target.

**Why.** A game that runs from a link reaches people no installer does, and an agent can
hand a person something to play at once.

**Build.**
1. Spike (decision 0587, small): how scripts run in a browser. Either the script engine
   compiled to WebAssembly with the rest, or the browser's own engine under the same
   sandbox with math from `libm`. The test that decides: the scripted example and two proof
   games reach hashes equal to native.
2. Stage one: the simulation headless in WebAssembly (core, physics, scripts, jobs through
   the browser's WebAssembly), files from memory, proven by hash equality in a headless
   browser in CI.
3. Stage two: drawing through WebGPU, input, audio, saves in browser storage, a loading
   page; no threads unless the page headers allow them, with a single-thread fallback.
4. Stage three: `package_build` target `web` (a folder to upload) and a note on hosting.

**Done when.** Each stage's hashes equal native in CI; a proof game is playable from a
static folder; the download size and start time are recorded; limits (no ray tracing, no
child processes, storage caps) are documented.

## PLT-3 Android phones, tablets and standalone headsets

- Status (PLT-3): done 2026-12-16, PR 486, level slice, OWN-8 pending, phone frame budgets pending
- Proof (PLT-3): CI `package` job `android`: Cloudstep APK on an x86-64 emulator (API 34), device
  hash equal to the desktop's for 600 ticks, windowed run sent home and back (`suspends` >= 1).
  `cargo test -p engine-assets --features phone-blocks --lib compress`; `materials` phone test;
  `engine-core` quality and touch; `engine-package --lib android`. Decisions 0591-0593.
- Unchecked (PLT-3): no real phone, tablet or headset; arm64 APK never started (CI runs the
  x86-64 one); ASTC/ETC2 never drawn by a GPU here (lavapipe lacks both); frame budgets per
  device class not recorded; no store signing.
- Tier: Opus. Size: L. Wave: 3.
- Needs: AST-12, INP-2 touch follow-up, owner's review (the platform glue is foreign
  calls), an owner device session.
- Decisions: 0591, 0592, 0593.
- Touches: window and GPU set-up, audio device, packaging, a build recipe.

**Build.** The activity lifecycle (pause, resume, surface loss without losing the
session); touch as recorded inputs with tap, drag and pinch helpers; textures in the
formats phones use; a package target producing an installable file from the pack format;
quality presets for phone GPUs. Standalone headsets reuse this with the OpenXR path (XR-4).

**Done when.** An emulator job in CI starts a proof game and matches hashes; a real device
run is an owner session; frame budgets for one named device class are recorded.

## PLT-4 Devices the engine already targets

- Status (PLT-4): done 2026-12-14, PR 456, level slice, OWN-8 pending
- Proof (PLT-4): `cargo test -p engine-cli --test device_check` (a whole package passes; a
  missing listed file fails the exit code and the report still names it); cloudstep folder
  run by hand: hash `331d72c7...d642`, equal to CI's. Linux x86-64 container, software GPU.
- Unchecked (PLT-4): never run on a handheld PC, a Frame or any real GPU; pads, high-refresh
  and headsets are not part of it. Decision 0594, PACKAGING.md "Checking a package on a device".
- Tier: Sonnet. Size: S. Wave: 1.
- Needs: none. The runs on real devices are owner session OWN-8, after this lands.
- Decisions: 0594.
- Touches: PACKAGING.md, `docs/ai/proofs/` (the packaging proof file), check scripts.

**Today.** Packages for Windows, Linux, a handheld PC and an ARM64 headset computer are
built in CI (decision 0140); none has run on the real device.

**Build.** A check list and a single command per device that runs a packaged proof game,
its scenario test and a short stability run and writes one report file a person can send
back; fix what the reports show.

**Done when.** The command exists and is tested on CI machines, and the status line ends
`OWN-8 pending`. When the owner's reports come back, whoever relays them records them in
the packaging proof file and narrows the UNVERIFIED lines.

## PLT-5 Seams for closed platforms

- Status (PLT-5): done 2026-12-14, PR 456, level slice
- Proof (PLT-5): `cargo test -p engine-audio --test outside_device` builds and runs a project
  outside the workspace whose own kira `Backend` plays through `Player::with_backend`. Page
  CLOSED-PLATFORMS.md lists each seam with its file and trait or function. Decision 0595.
- Unchecked (PLT-5): only the audio output is proven from outside; the page marks window,
  process and packaging seams as gaps. No console exists in this repository.
- Tier: Sonnet. Size: S. Wave: 3.
- Needs: none.
- Decisions: 0595.
- Touches: one new doc page in the AI docs folder.

**Build.** Console development kits are under agreements that keep their code out of an
open repository, so console ports are not planned here. Document what a port would replace
(window, GPU set-up, audio device, pads, files, saves, platform services, packaging) and
check that each is reachable without forking a crate.

**Done when.** The page lists each seam with its file and trait or function, and a test
build replaces one seam (the audio device) from outside the workspace.

## XR-1 A worn headset

Not a package: an owner session (see [owner.md](owner.md)). UNVERIFIED.md says headset
support has only run against a simulated headset. Everything below stays "slice" in
STATUS.md until that session.

## XR-2 Headset frame cost

- Status (XR-2): open
- Tier: Opus. Size: M. Wave: 2.
- Needs: owner's review (changes inside the reviewed OpenXR files), XR-1 for the proof.
- Decisions: 0600, 0601.
- Touches: `crates/engine-openxr/src/lib.rs`, `crates/engine-openxr/src/gpu.rs`,
  `crates/engine-render/src/renderer/multiview.rs`.

**Today.** The renderer can draw both eyes in one pass (decision 0285) and has fixed
foveation (decision 0082); the headset path does not use the single pass yet, submits no
depth, and cannot follow the eyes.

**Build.** Both eyes in one pass into the runtime's image array; a depth layer for better
reprojection; the runtime's foveation where offered and eye-tracked foveation where the
device reports gaze (the loop's `Gaze`, decision 0990; ask for the eyes only as it does); automatic resolution to hold the headset's rate (with FRM-8).

**Done when.** The simulated headset job shows fewer passes and draw calls for the same
images; a worn-headset run records frame times before and after; each feature falls back
cleanly when the runtime lacks it.

## XR-3 Hands, touch and mixed reality

- Status (XR-3): open
- Tier: Opus. Size: M. Wave: 2.
- Needs: UI-3 (touchable widgets), ANI-4 for arms, INP-6 (grab lives there since decision
  0333); XR-1 for proof.
- Decisions: 0602, 0603.
- Touches: `crates/engine-xr/src/systems.rs`, `crates/engine-openxr/src/controls.rs`.

**Build.** Tracked hand joints as poses (ANI-9 shapes the fingers); poking world UI with a
finger; climbing; haptic patterns for INP-6's feedback events; two-handed grab is INP-6's; a passthrough background where the runtime offers one;
recentring and seated or standing modes as player settings.

**Done when.** Each interaction has a scripted-pose test in the simulated headset; the
skill `sproutyard-make-vr` covers them; worn checks wait for an owner session
(`OWN-3 pending`).

## XR-4 Standalone headsets

- Status (XR-4): open
- Tier: Opus. Size: M. Wave: 3.
- Needs: PLT-3, XR-2.
- Decisions: 0604.
- Touches: the Android package target, the OpenXR loader path.

**Build.** The Android build with the mobile OpenXR loader, the store's required manifest
entries, and a quality preset that holds the device's frame rate.

**Done when.** The build installs and starts in an owner session; frame times recorded.

**Later, not planned now.** Phones from the other major vendor (needs its computers and
account), Windows on ARM (expected to work after PLT-1's host work; check when a machine
exists).
