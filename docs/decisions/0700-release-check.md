# 0700: The release check

Date: 2026-12-16. Status: accepted (package DOC-5). Focuses 1 (modularity), 2 (limited
context), 3 (performance), 4 (graphics: unchanged).

## Context

A tag already builds archives and opens a draft release (decision 0141). Nothing checked that
the changelog said what changed (the 0.8.0 release prepared its section by hand from the pull
request list), what the promised surface did between releases, or whether the binary that is
about to ship still makes games and packages them. No crate is published.

## Options

1. A Rust subcommand `sproutyard release-check`.
2. A shell script, `scripts/release-check.sh`, next to `release-archive.sh`, with its
   changelog and surface steps tested by `engine-cli --test release_check`.

## Decision

Option 2. A release check reads git history and runs other tools (cargo, the release binary);
it belongs to the repository, not to the product, and a subcommand would add a CLI flag, an
operation-free command and generated reference pages for every user.

- The base is the newest `v*` tag before HEAD. A commit since it (first-parent, so one per merged
  pull request) is covered when its `#number`, its package id (`PLT-3`) or its short hash is in
  the section being released: `## [<Cargo.toml version>]` on a release branch or tag,
  `## [Unreleased]` otherwise. A change nobody sees goes on an `Internal:` line.
- The surface step prints added, changed and removed lines of `surface.txt` by kind; removing or
  changing one already needs a migration row (decision 0695), so this step only informs.
- The semver step runs `cargo semver-checks` on `engine-sdk` (decision 0698) against the base
  tag when the tool is installed (CI installs it) and `engine-sdk` existed then.
- The starters step makes a 2D and a 3D starter game with the release binary and runs their tests;
  the packages step packages one for every target the machine can build, and CI names the targets
  it must be able to build (`--expect-targets`).
- The publish step is a dry run of `cargo publish --workspace`. **It does not pass today** and
  only warns: path dependencies carry no version requirement, and whether the `engine-*` names
  are free on crates.io is unchecked. Publishing crates is the owner's choice (OWN-9), so the
  step becomes a failure (`--publish-required`) once the owner decides to publish; the work to
  make it pass is a package of its own, not part of this check.
- CI: the `release check` job of `release.yml`, on `release/*` branches, on a pull request that
  touches the release path and on a tag. Tagging and publishing stay with the owner.

## Consequences

- The first run found 37 merged pull requests missing from the changelog; the section under
  `[Unreleased]` was written with this change.
- A release now starts with the owner's commands in `docs/ai/roadmap/owner.md`, "Releasing".
