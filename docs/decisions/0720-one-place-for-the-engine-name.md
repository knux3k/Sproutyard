# 0720: The engine's name lives in one file, and a rename is one script

Status: accepted

## Problem

The first name was shared with a Mozilla crate, a JavaScript framework, a Ruby gem and
thousands of repositories, so the owner chose a new one and asked that a later change be
simple. The old name was spelled out in 1,429 files (36 crate names, 38 environment
variables, 26 skills, docs, scripts, CI).

## Decision

1. `brand.toml` at the repository root holds the display name, slug, variable prefix, the
   name before the last rename, the author name, the repository and the frozen format tags and
   paths. `marionette-core` builds it into constants (`brand::NAME`, `SLUG`, `ENV_PREFIX`,
   `LEGACY_SLUG`; `build.rs` parses its few `key = "value"` lines). The CLI name, the MCP server
   name and per-user folders read the constants.
2. `tools/rename-brand.sh <slug> "<Name>"` rewrites every tracked text file outside
   `frozen_paths`, renames files and skill folders that carry the old slug, and updates
   `brand.toml`. The first run (`--first-sweep`) also renamed the 36 crates once to the
   brand-neutral prefix `engine-*`. Crates are not published, so a later rename never touches a
   crate folder, an import or `Cargo.lock`; a publish step would add the public name then.
3. `crates/marionette-cli/tests/brand_guard.rs` fails when the previous name appears outside
   the allowed spots: frozen paths (decision records, changelog, session log, migrations,
   frozen fixtures), frozen format tags, the author name and the repository URL.
4. A per-user config folder, a project's spend ledger and similar data found only under the
   previous name are still used (`brand::user_dir`, `brand::project_file`), so a rename does
   not reset a spend cap.

## What stays on purpose

- Format tags inside saved files (`marionette.scene`, `marionette.json` and the others listed in
  `format_tags`). Renaming them would need a new format version, a loader for the old one and
  new frozen fixtures for every file kind (decision 0695). Opaque ids cost nothing and a future
  decision may add neutral ones with a reader for both.
- `Marionette Contributors` as the legal author of past commits, licenses and pool credits.
- Environment variables read the new prefix only. Before 1.0 a minor version may break, and
  `docs/ai/MIGRATIONS.md` says which variables moved.

## Needs the owner

Renaming the GitHub repositories (GitHub redirects the old address), a release under the new
name, the trademark search, and each game's dependency (its pin and the same script).

## Pinned hashes that moved

Text that a scene or a made game carries now says the new name, so three state hashes of the
menus kit's tests (`kit-menus`, `kit-menus-play`, `kit-menus-settings`: the credits line "made
with ...") and the starter digest of `starter.rs` moved. Nothing else did: the drift hash and
every frozen fixture are unchanged. The `generator` text inside generated model files, the
example texts drawn in the UI reference images and the save header keep their old spelling,
so those files, pinned hashes and images did not change.
