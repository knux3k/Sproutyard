# START HERE

Entry point for any agent working on Sproutyard, written for an AI reader. Every claim below can
be checked against a repo-relative path, a command or a test name.

Load as little as the task needs (focus 2, decision 0061). The always-read set is small and its
size is checked by `crates/engine-cli/tests/doc_budget.rs`; everything else is read only
when the task calls for it, and then only the section that matters.

## Always read (about 12 KB)

1. [RULES.md](RULES.md): what you may decide alone and what needs the owner.
2. [FOCUSES.md](FOCUSES.md): the four standing focuses and the open gaps.
3. [STATE.md](STATE.md): status per plan line and, in short, what is unchecked.

Before building on a feature, look up its level (slice, usable, proven) in [STATUS.md](STATUS.md).

Planned work is in [ROADMAP.md](ROADMAP.md) (decision 0330): packages with a model tier each.
To do one, read its first five sections and your package in one area page. Before other
engine work, search `docs/ai/roadmap/` for it: if a package covers it, take the package as
ROADMAP.md says; if you build only a part of one, start your pull request's title with the
package ID and say under the package what main now has.

## Skills first

For a task with a procedure, load its skill instead of a doc: `.claude/skills/<name>/SKILL.md`
(index in `AGENTS.md`; agents that read skills load them by themselves; decision 0160). The
table below is for everything else.

## Read when the task needs it

| Task | Read |
| --- | --- |
| Pick or do planned work | [ROADMAP.md](ROADMAP.md), "Take a package", then one page under `docs/ai/roadmap/` |
| Rename, remove or reshape a scene field, component, operation, flag, script call or error code | [COMPATIBILITY.md](COMPATIBILITY.md) and [MIGRATIONS.md](MIGRATIONS.md) |
| What is unchecked in an area | your area in [UNVERIFIED.md](UNVERIFIED.md), and the `Unchecked` lines in its roadmap page |
| Make a game from one idea (game starter) | [STARTER.md](STARTER.md) |
| Change engine code | [CODE-RULES.md](CODE-RULES.md), the crate map and the relevant section of [ARCHITECTURE.md](ARCHITECTURE.md) |
| Add a component, system, operation, crate, scene, test | the recipe in [HOWTO.md](HOWTO.md) |
| Build, test, toolchain, durations, no GPU | [ENVIRONMENT.md](ENVIRONMENT.md) |
| Rerun or add a proof (hashes, reference images, test names) | one file of `docs/ai/proofs/` (index: [PROOFS.md](PROOFS.md)) |
| Find why something was chosen | [DECISIONS.md](DECISIONS.md), then one record in `docs/decisions/` |
| When something changed | [SESSION-LOG.md](SESSION-LOG.md), or `git log` |
| Assets and licenses (normative) | [ASSETS-AND-LICENSES.md](ASSETS-AND-LICENSES.md) |
| Child processes, temp files, logs, leaks (normative) | [MEMORY-AND-CRASHES.md](MEMORY-AND-CRASHES.md) |
| Budgets and measuring | [PERFORMANCE.md](PERFORMANCE.md) |
| Culling, level of detail, anti-aliasing, frame cost controls | [RENDER-COST.md](RENDER-COST.md) |
| Hot loops in TypeScript | [JOBS-TS.md](JOBS-TS.md) |
| Game shaders (WGSL) | [SHADERS.md](SHADERS.md) |
| Unity or Unreal code | [PORTING.md](PORTING.md) |
| Port the engine to a closed platform (what to replace) | [CLOSED-PLATFORMS.md](CLOSED-PLATFORMS.md) |
| Stability modes | [STABILITY.md](STABILITY.md) |
| Package a game (Windows, Linux, Steam Deck, Steam Frame) | [PACKAGING.md](PACKAGING.md) |
| Run a game in a web page (WebAssembly) | [WEB.md](WEB.md) |
| Generating images and models | [GENERATION.md](GENERATION.md) |
| Models from CAD (STEP files) | [CAD.md](CAD.md) |
| The six proof games and their gaps | [PROOF-SCENES.md](PROOF-SCENES.md) |
| Add or update a skill | `.claude/skills/engine-add-skill/SKILL.md` |
| Terms | [GLOSSARY.md](GLOSSARY.md) |

Generated reference in `docs/ai/reference/` (large; search it, do not read it whole):
[operations](reference/operations.md), [components](reference/components.md),
[CLI](reference/cli.md), [porting map](reference/porting-map.md), [jobs.d.ts](reference/jobs.d.ts),
[sproutyard.d.ts](reference/sproutyard.d.ts), [surface](reference/surface.txt) (every promised
name, decision 0695). To use one operation, pick it from the summary
table at the top of operations.md (or `sproutyard ops`), then search for `` ## `<name>` ``.

`docs/DESIGN.md` is the product definition (brief, plan lines 1 to 10, principles).

## First five minutes

```bash
cargo build
cargo test
cargo run -q -p engine-cli -- run examples/drift.scene.json --headless --ticks 1000 --seed 1
```

The last command must print
`7441258fdf64141911d44e0608c48498897564168684fdd86cd244e149926558`. If it does not, stop and
find out why before changing anything (see the determinism section of ARCHITECTURE.md).

## Every session ends by

1. `cargo fmt --all -- --check`, `cargo clippy --all-targets -- -D warnings`, `cargo test`.
2. `cargo run -q -p engine-cli -- docs` if operations, components or CLI flags changed
   (the test `generated_reference_docs_are_current` fails otherwise).
3. Recording the work. A roadmap package: its status, proof and unchecked lines under its
   own package, as "Take a package" in [ROADMAP.md](ROADMAP.md) says; it edits no shared
   list, so parallel packages do not collide. Other work: updating [STATE.md](STATE.md),
   adding one row to [SESSION-LOG.md](SESSION-LOG.md), new proofs to
   [PROOFS.md](PROOFS.md)'s files, what is unchecked to [UNVERIFIED.md](UNVERIFIED.md), and
   marking gaps you closed in [FOCUSES.md](FOCUSES.md).
4. A decision record in `docs/decisions/` for every choice between real alternatives.
5. Small commits; then `cargo clean` if disk space matters.
