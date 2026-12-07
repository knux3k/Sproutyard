# Working rules for agents (Sproutyard)

This file and `CLAUDE.md` hold the same rules.

**Open `docs/ai/START-HERE.md` first.** It names the small always-read set (rules, the four
focuses, current state) and what to read per task. `docs/DESIGN.md` defines what the
engine is.

## Always

- Build and check before every commit:
  `cargo fmt --all -- --check`, `cargo clippy --all-targets -- -D warnings`, `cargo test`.
- The drift hash must stay
  `7441258fdf64141911d44e0608c48498897564168684fdd86cd244e149926558`
  (`cargo run -q -p engine-cli -- run examples/drift.scene.json --headless --ticks 1000 --seed 1`).
- Change scenes through operations (`sproutyard op <name> '<json>'`, `sproutyard ops`) or the
  MCP server (`sproutyard mcp`); both run the same code.
- Follow the determinism rules in `docs/ai/ARCHITECTURE.md` and the memory and crash rules in
  `docs/ai/MEMORY-AND-CRASHES.md` (children via `engine_host::spawn`, temp files via
  `engine_host::temp_dir`, every log or cache bounded).
- Record every real choice in `docs/decisions/`; `docs/ai/DECISIONS.md` says where it is indexed.
- Regenerate `docs/ai/reference/` with `cargo run -q -p engine-cli -- docs` when operations,
  components or CLI flags change.
- No names, identifying details or machine details in any file or commit message
  (`docs/ai/RULES.md`, decision 0016).
- Standing approval from the owner: threads may commit, push their own `claude/` branches as
  Marionette Contributors, open PRs and merge them when CI passes, without asking each time.
- Ask the owner before pushing to main, publishing, spending, deleting outside the repository,
  or opening windows or sound on a user's machine.
- A task with a procedure has a skill in `.claude/skills/` (index below); a feature an agent
  would use gets one (`engine-add-skill`).
- Weigh every change against the four focuses in `docs/ai/FOCUSES.md`: modularity (including
  custom code), limited context and token use, performance, graphics.
- Planned work is in `docs/ai/ROADMAP.md`: take a package the way it says.
- End every session by recording its work: a roadmap package in its roadmap page, other work
  in `docs/ai/STATE.md` and a row in `docs/ai/SESSION-LOG.md`.

## Skills

A skill is the tested procedure for one kind of task. Before a task, open the one that
matches: `.claude/skills/<name>/SKILL.md` (agents that read skills load them by themselves;
`sproutyard op skills_get '{"name": "<name>"}'` prints one). New skill: `engine-add-skill`.

| Skill | Task |
| --- | --- |
| `engine-add-operation` | add an operation, component, resource or system to the engine |
| `engine-add-scene-or-mode` | add an example or proof scene with its stability mode and reference image |
| `engine-add-skill` | add or update a skill |
| `engine-finish-change` | checks, records and hygiene before every commit |
| `engine-rename-brand` | rename the engine's public name in one pass |
| `sproutyard-add-rust-code` | a game's own Rust module and operations |
| `sproutyard-animate-model` | play and blend animation clips |
| `sproutyard-build-scene` | create or change a scene through operations |
| `sproutyard-find-assets` | find, import or pool an asset in the required order |
| `sproutyard-find-slowdown` | measure and fix slow ticks, frames, hitches |
| `sproutyard-generate-assets` | generate images, textures and models from recipes |
| `sproutyard-handoff` | start, claim and hand off work in a game project |
| `sproutyard-inspect-scene` | see the editor view, pick entities at pixels, inspect and frame |
| `sproutyard-light-scene` | lighting and post-processing |
| `sproutyard-make-game` | a playable game from one idea or brief |
| `sproutyard-make-vr` | headsets through OpenXR, grab and throw, VR movement |
| `sproutyard-multiplayer` | co-op lockstep, lobbies, Steam, achievements, cloud saves |
| `sproutyard-package-game` | package a game for Windows, Linux, Steam Deck, Steam Frame |
| `sproutyard-port-unity-unreal` | port Unity or Unreal code |
| `sproutyard-round-worlds` | round planets; navigation on planets, flat levels and 2D maps |
| `sproutyard-save-games` | save slots, autosave, versions and migrations |
| `sproutyard-synth-audio` | synth voices, streamed music, generated samples, audio checked as numbers |
| `sproutyard-test-game` | scenarios, replays, stability soaks |
| `sproutyard-tune-render-cost` | level of detail, render scale, foveation, anti-aliasing |
| `sproutyard-world-ui` | panels, buttons and text in the 3D world, pointer and touch input |
| `sproutyard-write-job` | hot loops in job TypeScript |
| `sproutyard-write-script` | gameplay scripts in TypeScript |
