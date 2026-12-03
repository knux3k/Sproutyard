---
name: engine-finish-change
description: Close out an engine change - format, lint, tests, drift hash, reference docs, decision record, state and session log. Use when about to commit or open a pull request in the engine, or when a hygiene, doc budget or generated-docs test fails.
---

# Finish a change (engine work)

## Checks, in this order

```bash
cargo fmt --all -- --check
cargo clippy --all-targets -- -D warnings
cargo test
cargo run -q -p marionette-cli -- run examples/drift.scene.json --headless --ticks 1000 --seed 1
```

The last line must print the drift hash in `CLAUDE.md`. If operations, components or CLI
flags changed: `cargo run -q -p marionette-cli -- docs`, and commit `docs/ai/reference/`.
Once per clone, check messages as you commit: `git config core.hooksPath scripts/git-hooks`.

## Records

A roadmap package (it has an ID in `docs/ai/ROADMAP.md`) records only what "Take a package"
there lists: decisions under its own numbers, and its status, proof and unchecked lines
under its own package. It leaves the shared files below alone. Other work:

1. A decision record for every choice between real alternatives: the number as
   `docs/ai/DECISIONS.md` says (check the default branch right before choosing), sections
   as in `docs/ai/HOWTO.md` "Add a decision record", one line in `docs/ai/DECISIONS.md`.
2. `docs/ai/STATE.md`: status per plan line only. What was not checked goes under its area
   in `docs/ai/UNVERIFIED.md`. Proofs (hashes, test names, measurements) go in the area
   file under `docs/ai/proofs/` (index and rules: `docs/ai/PROOFS.md`).
   A feature's level (slice, usable, proven) and its evidence go in `docs/ai/STATUS.md`:
   add or move its row when the change adds a feature or new evidence (decision 0274).
3. One row in `docs/ai/SESSION-LOG.md`.
4. Mark gaps you closed in `docs/ai/FOCUSES.md`.

Either way: a skill that names what you changed is updated in the same change
(`crates/marionette-cli/tests/skills.rs` fails on stale names).

## Hygiene (tests enforce these)

- No personal names, identifying details, machine details or absolute paths in any file or
  commit message. Say "the project owner", "the engine repository", a generic hardware class.
  Patterns: `docs/ai/forbidden-patterns.txt`.
- Commit identity `Marionette Contributors`; AI credit is a plain `Co-Authored-By: Claude`
  trailer with no address and no links.
- The always-read docs stay under their size budget
  (`crates/marionette-cli/tests/doc_budget.rs`): move detail out instead of raising a limit.
- Nothing measured on one machine is stated as general: say where a number came from, and
  list what was not checked (`docs/ai/UNVERIFIED.md`; a roadmap package: its own
  "Unchecked" line).

## Right before merging

CI saw the branch with main as it was at the last push. Try it with main as it is now,
without pushing:

```bash
git fetch origin main && git merge --no-commit --no-ff "$(git ls-remote origin refs/heads/main | cut -f1)"
cargo test -p marionette-cli --test compat --test doc_budget --test repo_hygiene --test skills
cargo test -p marionette-script --test typings_check   # needs tsc; else it skips
cargo test -p marionette-port --test table_names
```

Already up to date, or all pass: `git merge --abort` if a merge is open, then merge the
pull request. Otherwise finish the merge, fix it (often only the docs command), push, wait
for CI and try again. A new test file that reads the whole repository joins this command.

## Needs the owner first

Pushing, publishing, spending, deleting outside the repository, opening windows or sound on
a user's machine. Design choices do not: decide, record, continue.

## When a test fails

| Test | Usual cause |
| --- | --- |
| `generated_reference_docs_are_current` | run the docs command above |
| `every_scene_has_a_stability_mode` | skill `engine-add-scene-or-mode` |
| `always_read_docs_fit_the_budget` | a doc grew; split it by task |
| `roadmap_packages_are_well_formed` | a roadmap status, proof or decision line is malformed, repeated or under the wrong package |
| the skills tests | a skill names an operation, flag, type or path that no longer exists |
