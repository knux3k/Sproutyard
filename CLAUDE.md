# Working rules for Claude (Marionette)

This file and `AGENTS.md` hold the same rules.

**Open `docs/ai/START-HERE.md` first.** It names the small always-read set (rules, the four
focuses, current state) and what to read per task. `docs/DESIGN.md` defines what the
engine is.

## Always

- Build and check before every commit:
  `cargo fmt --all -- --check`, `cargo clippy --all-targets -- -D warnings`, `cargo test`.
- The drift hash must stay
  `7441258fdf64141911d44e0608c48498897564168684fdd86cd244e149926558`
  (`cargo run -q -p marionette-cli -- run examples/drift.scene.json --headless --ticks 1000 --seed 1`).
- Change scenes through operations (`marionette op <name> '<json>'`, `marionette ops`) or the
  MCP server (`marionette mcp`); both run the same code.
- Follow the determinism rules in `docs/ai/ARCHITECTURE.md` and the memory and crash rules in
  `docs/ai/MEMORY-AND-CRASHES.md` (children via `marionette_host::spawn`, temp files via
  `marionette_host::temp_dir`, every log or cache bounded).
- Record every real choice in `docs/decisions/`; `docs/ai/DECISIONS.md` says where it is indexed.
- Regenerate `docs/ai/reference/` with `cargo run -q -p marionette-cli -- docs` when operations,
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
