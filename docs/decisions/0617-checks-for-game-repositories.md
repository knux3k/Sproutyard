# 0617: Checks for game repositories

Date: 2026-12-06. Status: accepted. Package SHP-5. Focuses 1 (modularity), 2 (limited
context).

## Context

Games live in their own repositories and pin an engine commit. Each should check itself on
every change, the way the engine does, without an agent writing a GitHub workflow by hand
(which takes many tokens and gets the software GPU, the glibc floor and the caches wrong).

## Options

1. A workflow that runs each check as its own step. Readable on GitHub, but nothing can run
   those steps outside GitHub, so the engine could only check the file's text.
2. A reusable workflow in the engine repository that games call. One copy to fix, but a
   game would then follow the engine's default branch unless it pins it too, and a private
   game would depend on a file it cannot see change.
3. Operation `project_ci` writes two files into the game: a workflow that builds the engine
   at a pinned commit (or the game's own binary when it has a `Cargo.toml`) and a short
   script, `.github/marionette-ci.sh`, that holds every game check. The workflow runs only
   that script for the game.

## Decision

Option 3. The script runs `project_validate`, `test_run` (when there are tests) and the
fast stability modes (when there is a suite), and fails when any of them reports a failure
as data (the operations return results, not exit codes). The same script runs on a
developer's machine and in the engine's own test (`crates/marionette-cli/tests/project_ci.rs`),
which makes both starter games, writes their checks and runs the script, so the engine's
CI proves exactly what a game's CI will run.

- Pin: `engine_rev`, a full commit id; a game with its own binary takes it from its
  `Cargo.lock` by default. Rerunning the operation moves the pin and rewrites both files.
- Runners: Linux and Windows, with lavapipe and WARP as in the engine's own CI, and
  `Swatinem/rust-cache` keyed by the pin.
- Packages on a `v*` tag through `marionette package`, one job per target (default
  linux-x64 and windows-x64), Linux through zigbuild and the engine's sysroot script for
  the glibc 2.31 floor; the zips are workflow artifacts. Uploading to a store stays a
  person's step.
- A game without `stability/suite.json` gets one `sim` mode per scene with random input; an
  existing suite is kept. `.gitattributes` keeps the script's line ends LF, since a Windows
  checkout would otherwise give bash a CR it refuses.

Rejected: option 2 for the pin and visibility reasons above; option 1 because its steps
cannot be proven before a game's first push.

## Focuses

Modularity: the files are plain text the game owns; nothing in the engine changes for a
game that does not call the operation. Limited context: one call replaces a hand-written
workflow, and its answer is a few lines. Performance and graphics: not affected; CI builds
the engine in release once per pin and reuses the cache.

## Not checked

The workflow on real GitHub runners (no game repository ran it yet), the Windows run of the
script, and the tag's package jobs. The engine test checks the workflow's text and runs the
script on Linux.
