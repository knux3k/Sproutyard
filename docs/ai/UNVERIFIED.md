# Unverified: written or assumed, not yet checked

Moved out of STATE.md and grouped by area (decision 0330). A line here says what has not
been checked on real hardware, on real content or by a person, and what would check it.
Read your area before building on it.

- Work outside the roadmap adds a line under its area's heading when it lands something
  with a part it could not check. Remove or narrow a line in the change that checks it.
- A roadmap package adds nothing here: its `Unchecked` line under its own package is its
  record (ROADMAP.md, "Take a package"), so parallel packages do not meet in this file.
  List those with `grep -rh -A2 "^- Unchecked" docs/ai/roadmap/`; they stay there
  (decision 0331).
- Checks that need a person, a device, money or an account are grouped into sessions in
  [roadmap/owner.md](roadmap/owner.md); name the session at the end of the line.
- "One desktop GPU" below is the single hardware GPU the project has run on (an RTX 2080).
  "Software GPU" is Mesa lavapipe in a Linux container or in CI.

## Core and scripts (CORE, SCR)

- Indexed edits, script speed, children (0270 to 0272): timed in a cloud container only.
- Save capture timings (decision 0073): from a 4-core Linux container only.
- Job TypeScript speed on a desktop CPU and on ARM CPUs: only a 4-core x86-64 container was
  measured (the whole test suite passes on ARM64 in CI, decision 0140). Job schedules,
  `engine.jobs` and the swarm hash on Windows were first seen in the CI run of decision
  0070. `JobDraw` has been drawn only on the software GPU.

## Rendering and frames (REN, FRM)

- Nothing has run on AMD, Intel or Apple GPUs. Reference-image tolerance on those GPUs and
  on Mesa lavapipe is unchecked. (OWN-1)
- Game meshes, shaders and images (0180 to 0182, 0184), the renderer work of 0280 to 0285
  and the roadmap's REN, FRM and UI looks: software GPU and one desktop GPU, offscreen
  (OWN-1 of 2026-12-06 and 2026-12-11, proofs/hardware-gpu.md). `surfaces` and the `edges-*` images were
  just over tolerance on the desktop GPU (2026-12-10); they are now compared softened
  (decision 0734), not yet rerun there.
- Opt-in looks (0063), bloom, local light shadows, environment, glTF emissive (0064 to
  0067): software GPU and one desktop GPU, offscreen (numbers in the decisions and
  PROOFS.md).
- Render cost controls (0080 to 0082): one desktop GPU offscreen only; not in a headset.
  Scale together with foveation has not been re-timed.
- Ray tracing (0093): software GPU and one desktop GPU; skinned models are not traced.
- Performance: the realistic scene, the fast stability budgets, `perf_suite` and each look
  were timed on one desktop GPU (proofs/performance.md, proofs/hardware-gpu.md). Other timings come from a container with the
  software GPU. `bench --headset` emulates two eyes offscreen; nothing was timed in a
  headset. (OWN-1, OWN-3)

## Animation (ANI)

- Blend spaces, overlays, skinned drawing: now also checked on a real third-party rig (the
  knight, decision 0450: pose numbers, vertex bounds, one image). Still unchecked: a
  hardware GPU, a rig from a paid tool, a real FBX export of a rigged character, morph
  targets on a real character. (ANI-1, OWN-1)

## Audio (AUD)

- Synth and streamed audio (decision 0220): checked as numbers; played through a real
  device twice (proofs/play.md); nobody has listened. The device buffer size is the setting
  `audio.buffer`; no real device has been asked for one. (OWN-2)
- 3D sound and music layers (decision 0075): the `hear` numbers and music levels are
  tested; kira voices, glides, the rear low-pass, Doppler, synced stem start and
  `Player::set_head` have never played through a real audio device or a headset. (OWN-2)

## Input, window and UI (INP, UI)

- Window (proofs/window.md; the editor too): pads on hardware (the pad backend of decision
  0172 has not met a real pad), high-refresh screens, clicks, speakers, Linux and macOS
  screens. (OWN-8)
- World-space UI (decisions 0200, 0201): checked offscreen on the software GPU and by CPU
  timing only; not on the RTX 2080, in a headset, with a TrueType font, or with
  hand-tracked touch. (OWN-3)

## Assets, generation and porting (AST)

- CC0 pool archive downloads by URL (Kenney, Quaternius, KayKit; decisions 0041, 0561):
  tested only against scripted answers. On 2026-12-16 Kenney's download links answered 403
  to a plain GET (they are issued to a browser session) and Quaternius links its packs on
  another host, so both were added from downloaded archives; KayKit's GitHub archive URL was
  not fetched (the build machine's proxy refused it). Poly Haven and ambientCG search and
  ingest ran against a capture of the real sites and pass. (AST-13)
- Unity prefab import (decision 0040): tested only on hand-written prefab files in Unity's
  text format, not on prefabs saved by the Unity editor or on a real pack. The model-root
  override rule, the nested file-id rule and the half turn for converted models are from
  knowledge of Unity's serializer, not checked in the editor. (OWN-7)
- Unity importer on real files: checked read-only (dry run plus the readers, nothing
  written) on one Unity project and five `.unitypackage` files (about 5,700 files, 214
  materials, 800 textures). Engine content was refused as expected (TextMesh Pro
  resources, XR Interaction Toolkit samples), every material parsed, the URP Lit and URP
  Unlit shader GUIDs matched real materials, and two JPEGs saved as `.png` led to content
  sniffing. Still unchecked: the HDRP Lit GUID, the Asset Store cache folder layout (no
  cache on the test machine), a real import with a person-written declaration, and
  binary-serialized materials.
- Unreal importer on real files: nothing from a real Unreal project has been imported. T3D
  material text is hand-written from knowledge of the editor's export format; the package
  class and `RelativeFilename` peek is tested on synthetic bytes; FBX from Unreal's own
  exporter is untested (the fixture is Blender writing Unreal's convention: +Z up,
  centimeters). Next check: a dry run over a project the owner has, with their permission.
  (OWN-7)
- FBX conversion: the nightly corpus (AST-2, decision 0542) imports about 1,000 public FBX
  files from Maya, 3ds Max, MotionBuilder, Blender (2.7x to 4.x), ZBrush, Revit and Marvelous
  Designer writers (binary and text, 7.0 to 8.0). Not covered: FBX 6.x and older (refused with
  a sentence), big-endian binary, Unity's own exporter, FBX from Unreal's exporter, a real
  Asset Store pack. Passing means no panic and sane numbers, not that a model looks right.
  (OWN-7)
- The pasted-license phrase list catches common wording only; it never grants permission.
- Porting tools against real projects: one real Unity slice (a factory game's Burst jobs,
  kept private, decision 0072) scanned and scaffolded; otherwise small hand-written samples
  and one Blueprint text snippet. No real Unreal project yet. Table entries for Unity and
  Unreal APIs are from knowledge of those engines, not checked against their current
  documentation (AST-11). The skeletons type-check against the generated script typings
  (decision 0022) only in tests with `tsc` installed.
- `port_serde` (0240): field order and float text unchecked against real JsonUtility files.
- Generation sample answers (`crates/engine-generate/tests/recorded/`) and the Tripo
  upload endpoint are hand-written from documentation; the network transport has only
  talked to a server on the same machine. Built with `--features net` only in Linux CI and
  the container.
- Provider plug-ins (`claude`, `qwen`, `tripo`): request and answer formats are written
  from documentation and tested against recorded shapes. The image and model providers
  have since been called live (STATE.md, line 7); the text provider has no recorded live
  call. The Qwen and Tripo prices and endpoints are from memory. The mock PNG pin depends
  on the locked `png` encoder version.

## Network (NET)

- Networking and Steam (0210 to 0215, 0565): separate processes over real UDP on one machine
  with injected delay and loss, but never two machines on different networks; the Steam
  backend has never run against a store client (first check: `steam_check`, app id 480,
  owner login). (OWN-6)

## Platforms and headsets (PLT, XR)

- Game packages (decision 0140): never run on a Deck, a Frame, a headset or a screen; Frame
  binaries ran headless on generic ARM64 Linux (CI) only, not in the Steam runtime. The
  command `device-check` (PLT-4) is ready; no device report has come back. (OWN-8)
- Headsets (0190): only a simulated headset; never worn (SteamVR, hands, haptics, 90 Hz).
  (OWN-3)
- Eye gaze (0990): scripted eyes only. Not seen on a real eye tracker: that the runtime gives
  gaze (also when streaming from a PC), what a blink and a withheld permission report, when
  calibration is asked for, how exact and how late the ray is. (OWN-3)
- Loading off the frame (0909, 0918): frame gaps measured on lavapipe in a debug build only
  (Xvfb window, Monado's simulated headset); the loading card has never been seen in a worn
  headset; on the web the build stays on the page's thread and was not run there.
- Loading in steps (0919): on a real GPU only the window with shaders already cached was
  measured, and the test's own start-up hides gaps under 33 ms. A first load with an empty
  shader cache, and the headset loop, were measured on lavapipe only. On the web the
  pipelines are built on the page's thread, one per frame. In a headset the loading's last
  frame prepares the world without drawing the eyes, so what the first eye drawing makes is
  made in a frame the player sees. The loading picture is painted on the CPU (about 5 ms) in
  its first frame. Environment maps, probes and crowds are still prepared in one frame.

## Tools and stability (TLS)

- Stability suite: frame budgets checked on one hardware GPU (RTX 2080, Windows; all 31
  fast modes pass, PROOFS.md); not on AMD, Intel or a headset, and the long soak has not
  run on a hardware GPU. Late model streaming (decision 0068) and the heap memory probe
  (decision 0069) checked on that GPU (PROOFS.md); a model still decoding at the warm-up
  sample can show as one-time growth in render modes. CI job `stability`: see the workflow
  runs.
- The nightly soak was cancelled at its time limit on all 19 scheduled runs so far
  (2026-11-13 to 2026-12-02) and leaves no report when cancelled: the long soak has never
  produced a result in CI. (TLS-1)
- Studio (0131): drawn offscreen on a software GPU only; the window and a real Claude Code turn
  have not run on a desktop. A person opening `sproutyard studio` on the PC and asking for one change checks it.

## Agents (AI)

- MCP over the handshake-free protocol revision 2026-07-28 (the SDK handles it; tests use
  the 2025-11-25 handshake). No real Claude Code client has connected; the `claude mcp
  add` line in `README.md` is unchecked. (OWN-4)
- Skills (decision 0160): the format and two agents' project skill folders were read from
  their documentation; one agent listed all 15 from the repository unprompted in the
  session that wrote them; no session has been watched choosing one for a task, and other
  agents reading `.agents/skills` is assumed from the open format. (AI-1)
- Game handoffs (decision 0161): tested with two claims in one working tree. No game has
  been worked on by several real agents, and claims are not checked against a remote.
  (AI-4)
- Starter (0150): made games have not been played by a person. (OWN-4)
- The roadmap (decisions 0330, 0331): sizes and tiers are estimates. Fresh threads took
  more than twenty packages on 2026-12-02 and none stopped on an open question. Which model
  tier each thread ran on was not recorded, so the tiers are still unchecked.

## Shipping, languages, docs (SHP, L10N, A11Y, DOC)

- Nothing yet beyond the package lines under platforms.
