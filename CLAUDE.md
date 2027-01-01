# Working rules for Claude (Sproutyard)

This file and `AGENTS.md` hold the same rules.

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
- A task with a procedure has a skill in `.claude/skills/`; a feature an agent would use gets
  one (`engine-add-skill`).
- Weigh every change against the four focuses in `docs/ai/FOCUSES.md`: modularity (including
  custom code), limited context and token use, performance, graphics.
- Planned work is in `docs/ai/ROADMAP.md`: take a package the way it says.
- End every session by recording its work: a roadmap package in its roadmap page, other work
  in `docs/ai/STATE.md` and a row in `docs/ai/SESSION-LOG.md`.

## Frame budget (90 Hz stereo, RTX 2080 class card)

A frame takes at most 9.5 ms (11.1 ms at the 99th percentile) and 6.5 GB of video memory, game
included. CPU and GPU overlap: each has 9.5 ms, never add them. Judge a frame with
`sproutyard bench <scene> --headset --in-flight 2`, single costs with `--in-flight 1 --gpu-passes`.

- CPU: extract at most 1.5 ms, record and submit 4.5 ms, tick 2.5 ms.
- Game to engine: flat arrays, one call per hook per frame, at most 4 MB a frame. No API that
  needs a call, an entity or a draw per copy.
- Hot loops: no allocation, `String`, name lookup or lock per instance. Per draw group, reuse last
  frame's. Split loops over thousands of items with `Jobs`.
- Colour targets: `Rgba16Float` or smaller; never `Rgba32Float`. A pass that needs no MSAA writes
  one sample. Half-size targets for screen effects where the picture allows it.
- A new full-screen pass, render target or per-pixel cost is off by default and states its
  measured GPU ms and its MB at 2 x 2480 x 2480 in its decision record.
- Label every number measured, calculated or assumed. Software drivers prove no GPU time.
