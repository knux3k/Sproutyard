# Proofs

Commands and tests that prove each done part of the engine, one file per area in
`docs/ai/proofs/`. Read only the file for the part you are changing.

| Area | File |
| --- | --- |
| Core and workspace (plan lines 1 and 2) | [proofs/core.md](proofs/core.md) |
| Renderer and looks (plan line 3) | [proofs/render.md](proofs/render.md) |
| Scripting and job TypeScript (plan line 4) | [proofs/scripting.md](proofs/scripting.md) |
| Agent interface, game Rust modules, skills and handoffs (plan line 5) | [proofs/agent.md](proofs/agent.md) |
| Input, physics, audio, UI and animation (plan line 6) | [proofs/play.md](proofs/play.md) |
| World-space UI and text (decisions 0200, 0201) | [proofs/ui3d.md](proofs/ui3d.md) |
| Providers, import, pool and generation (plan lines 7 and 8) | [proofs/assets.md](proofs/assets.md) |
| Proof scenes (plan line 9) | [proofs/games.md](proofs/games.md) |
| Performance, porting and saving | [proofs/performance.md](proofs/performance.md) |
| Game packages (Windows, Linux, Steam Deck, Steam Frame) | [proofs/packaging.md](proofs/packaging.md) |
| Scene editor view (plan line 10, decision 0130) | [proofs/editor.md](proofs/editor.md) |
| Save games (decision 0076) | [proofs/save-games.md](proofs/save-games.md) |
| Headsets through OpenXR (decision 0190) | [proofs/xr.md](proofs/xr.md) |
| Co-op networking, Steam, achievements, cloud saves | [proofs/networking.md](proofs/networking.md) |
| Round worlds and navigation | [proofs/navigation.md](proofs/navigation.md) |
| Windowed play on real screens, present modes, gamepads (decisions 0170 to 0173) | [proofs/window.md](proofs/window.md) |
| Game meshes, images and shaders (decisions 0180, 0181, 0184) | [proofs/game-meshes.md](proofs/game-meshes.md) |
| Owner session OWN-1, hardware GPU pass | [proofs/hardware-gpu.md](proofs/hardware-gpu.md) |
| Full test pass: runs, fixes, mutation sample | [proofs/test-pass.md](proofs/test-pass.md) |

## Adding a proof

- Add it to the file of its area, under a heading that names the feature and its decision.
  Say what was run, on what class of machine, and what was not checked.
- A new area gets a new file `docs/ai/proofs/<area>.md` and a row here. Do not create other
  overflow files in `docs/ai/`.
- Each file stays under the size limit in `crates/engine-cli/tests/doc_budget.rs`; when
  one fills up, split it by feature.
- Measurement tables that a doc explains (budgets, frame cost) stay with that doc; the proof
  entry links to it.
