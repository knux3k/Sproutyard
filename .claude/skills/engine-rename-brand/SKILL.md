---
name: engine-rename-brand
description: Rename the engine's public name (CLI, crates' docs, skills, variables) in one pass. Use when the owner picks a new engine name, or the brand guard test fails on a stray old name.
---

# Rename the engine (engine work)

The names live in `brand.toml` (decision 0720): display name, slug (CLI, MCP server,
skill prefix, per-user folders), variable prefix. Crates carry the neutral prefix `engine-`
(the sweep that adds it renames them once), so a rename never touches a crate folder, an
import or `Cargo.lock`.

## Steps

1. Check the new name first: crates.io (`<slug>` and `<slug>-engine`), GitHub repositories,
   a web search for a product or company, and the trademark database. The owner picks it.
2. Hold new package threads and let open pull requests merge: the rename touches about a
   thousand files.
3. On a branch from fresh main: `tools/rename-brand.sh <slug> "<Name>"`. It rewrites
   tracked text outside `frozen_paths`, renames files and skill folders that carry the old
   slug, and writes the new names and `legacy_slug` into `brand.toml`.
4. `cargo run -q -p marionette-cli -- docs`, then the usual checks. The drift hash must not move.
5. `cargo test -p marionette-cli --test brand_guard` lists any stray old name. Fix by hand only
   what the script cannot know, such as prose that quotes the old name on purpose.
6. Add a line under **Changed** in `CHANGELOG.md` and a row in `docs/ai/MIGRATIONS.md`.

## Stays as it was

- Frozen format tags inside saved files (`<old>.scene`, listed in `format_tags`): changing
  them breaks the compatibility promise.
- History: decision records, the changelog, the session log, frozen fixtures.
- The author name (`authors`) and the repository URL (`repo`, changed by hand after the
  owner renames the repository on GitHub, which redirects the old address).

## Needs the owner

Renaming the GitHub repositories, publishing a release under the new name, the trademark
search, and moving every game's pin (the game repositories change their dependency name
and run the same script).
