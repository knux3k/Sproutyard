# 0783: GitHub's checks use one fixed Rust version

Status: accepted. Amends 0260 (what checks a pull request).

## Problem

The workflows installed whatever Rust was the newest stable one. On 2026-12-24 Rust 1.101 came out,
its clippy found four places in old code, and every open pull request went red at once for lines
it had not touched. Nothing failed for whoever checked at home with an older clippy.

## Decision

Every workflow names the version: `dtolnay/rust-toolchain@1.101.0`. The four places are fixed. To
move to a newer Rust, one pull request changes the number in `.github/workflows/`, here and in
`docs/ai/ENVIRONMENT.md`, and fixes what the new clippy finds:
`sed -i 's/rust-toolchain@OLD/rust-toolchain@NEW/' .github/workflows/*.yml`.

A test in `repo_hygiene` fails when a workflow uses another version or `stable`.

## Alternatives

- A `rust-toolchain.toml`: one place instead of twenty, but it makes everyone who builds from
  source download that version, though 1.95 is enough, and the extra targets the packaging jobs
  install would go to another toolchain.
- Leaving clippy's findings as warnings: they would pile up unseen.

## Consequences

- A new Rust release changes nothing until someone takes it. Take one before each release, so
  fixes in the compiler and the standard library reach the packages.
- `rust-version` stays 1.95: the oldest Rust the engine supports, not the one it is checked with.
