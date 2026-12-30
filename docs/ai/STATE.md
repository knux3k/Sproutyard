# State

Rule: work outside the roadmap ends by updating this file and adding one row to
[SESSION-LOG.md](SESSION-LOG.md); a roadmap package ends as [ROADMAP.md](ROADMAP.md) says
and does not edit this file. Plan lines refer to `docs/DESIGN.md`. Proof commands and test
names for every done part are in [PROOFS.md](PROOFS.md); read only the section you need.
Standing priorities: [FOCUSES.md](FOCUSES.md).

## Status per plan line

"Landed" means in main with tests, not that a game can lean on it. How far each feature goes
(slice, usable, proven, with the evidence) is in [STATUS.md](STATUS.md) (decision 0274):
check a feature there before building on it, and update its row when your work moves it.

| Line | Topic | Status |
| --- | --- | --- |
| 1 | Workspace, CI | Landed: fast check on PRs, full suite on main, no merge queue on a personal repository (0260); tests in four cargo-nextest shares per system, full run on `v*` tags and by hand (0746); code rules enforced: `unsafe` only in listed FFI files (0104, QuickJS copy reviewed), no `unwrap`/`expect`/`panic!` outside tests (0105). `Arc::clone` for reference counts (0106). |
| 2 | Core | Landed: save games (0076), indexed edits (0270), parent and child transforms (0272); scene changes and restores build their world off the ticking thread (0909), in windows and headsets with the loading card (0918), whose new world's uploads and pipelines come in a few milliseconds a frame and whose save files are read off the frame (0919). |
| 3 | Renderer | Landed: opt-in looks (0063-0067), culling, level of detail (0080), cascades, environments, probes, ray tracing (0090-0093), mipmaps, alpha, particles, BC7, stereo (0280-0285); optimization pass (0102-0109, 0300-0304): realistic scene 6.45 ms vs Unity 13.4 windowed on an RTX 2080 (proofs/performance.md); skinned game meshes (0185). Game shaders with their own lighting read per-frame values (64 since 0709) and named light functions (0706). Game shaders draw both eyes in one stereo pass (0710); front-face culling and the target size in pixels for outlines (0711). In the lit shader an expensive function has one call site per entry point: FXC, wgpu's DX12 fallback on Windows, inlines every call (0598, Later). |
| 4 | Scripting | Landed: TypeScript (0022, 0271), job TypeScript from scenes and scripts (0070); a turn that leaves `self.state` alone skips its parse and stringify, other entities' state is parsed once per text (0733). |
| 5 | Agent interface (CLI + MCP) | Landed: skills (0160), handoffs and claims (0161), a game's own Rust modules and cargo features (0062, 0290). |
| 6 | Input, physics, audio, UI | Landed: joints (0310, 0311), windowed play (0170-0175), game-mesh colliders (0183), 3D sound and music (0075), world UI (0200, 0201), screen UI scaling (0322), synth (0220), game-made sounds (0221); characters walk on kinematic and child floors (0737). |
| 7 | Providers | Landed (0019, 0045, 0046); live Qwen and Tripo calls made. |
| 8 | Assets (import, pool, generation) | Landed: free recoloring (0749), owned library, Unity and Unreal importers, FBX conversion, prefabs (0027, 0029, 0040), generation (0045 to 0048), CC0 pool and search (0041). Planned: STEP models from CAD, AST-17 to AST-23 in [roadmap/cad.md](roadmap/cad.md) (0790); kernel: own crate from stepmesh (owner's choice). |
| 9 | Six proof scenes | Landed (0050): six games under `games/` with stability modes. Gaps found: `docs/ai/PROOF-SCENES.md`. |
| 10 | Later | OpenXR (0190), inspector (0130), co-op networking, achievements, cloud saves, Steam (0210 to 0213) landed; rest not started. |
| - | Game packages | Landed (0140): Windows, Linux, Steam Deck, Steam Frame (ARM64). |
| - | Public release | 0.1.0 tagged `v0.1.0` and published on 2026-12-06 (0141, 0142); wasmtime 48.0.11 first, for nine advisories. |
| - | Roadmap to a full engine | In progress (0330, refreshed by 0331, 0332, 0333 and 0334): [ROADMAP.md](ROADMAP.md), 239 packages on 22 area pages, 148 done on 2026-12-11; the optional world modules are in [roadmap/modules.md](roadmap/modules.md). What to start next: [roadmap/queue.md](roadmap/queue.md). Status per package: the grep under "Status board" there. |

## UNVERIFIED

What has been written or assumed but not checked on real hardware, on real content or by a
person is in [UNVERIFIED.md](UNVERIFIED.md), grouped by area (decision 0330). Read your
area's part before building on it. The short version:

- GPUs: the software GPU and one desktop GPU only; nothing on AMD, Intel or Apple.
- Headsets: a simulated headset only; never worn. Making things from prompts in the headset (`xr --create`, 0730) ran on Monado with a stand-in agent only. The `xr` report counts late frames and can list every frame (0707); no card time in a headset yet (XR-2). The SteamVR stand-in headset (0910) is checked in a fake vrserver only; it has never met real SteamVR.
- Audio: checked as numbers; nobody has listened.
- Importers and porting tools: little real content has passed through them.
- Networking: one machine only; the store backend never met a store client. Eight players (NET-17 to NET-20) ran as processes on one machine only; a server's save after weeks of play is untested.
- Packages: never run on the handheld or headset devices they target.
- Agents: no real MCP client has connected; starter games not played by a person.
- The nightly soak has never finished in CI: every run hit its time limit (TLS-1).
