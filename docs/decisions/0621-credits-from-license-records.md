# 0621: Credits and notices from the license records

Date: 2026-12-06. Status: accepted. Focuses 1 (modularity), 2 (limited context).

## Context

A package carried the engine's licenses and every linked Rust crate's (decision 0141), but
nothing named the game's own assets: where a pooled model came from, which provider made a
generated texture, which store license covers an owned prefab. The records already existed
(pool `asset.json`, generation `*.provenance.json`, owned-library `record.json`, a person's
`*.license.json` declaration) but `pool_fetch` and `prefab_instantiate` left the record
behind, so a project could not tell a recorded asset from a stray file (roadmap SHP-8).

## Decision

- `package_build` writes `CREDITS.txt` (for people) and `credits.json` (format
  `marionette.credits/1`, for a credits screen, UI-6) into the package root, from the
  records alone: pool assets with their name, author and library page; generated assets
  with provider and model; owned and declared assets with product, publisher, store and
  license; the embedded fonts when their license was bundled; the count of Rust crates in
  `licenses/THIRD-PARTY.txt`.
- An asset is a packaged file with an image, model (glTF buffers too), sound or font
  extension (`credits::ASSET_EXTENSIONS`). Scenes, scripts, shaders and other text are the
  game's own work and need no record.
- Records are tried in a fixed order: `<stem>.provenance.json` beside the file; `asset.json`
  (pool) or `record.json` (owned) in its folder or a folder above whose `files` lists it;
  then the most specific `*.license.json` among the game's files that covers it (`covers`
  relative to the declaration's folder, empty means the whole folder). A declaration that
  says `other_engines_allowed: no` covers nothing.
- An asset with no record refuses the package before any build, one error
  `package.no_license_record` per asset with its path in `file`. `package_targets` with a
  game lists them as `unlicensed`, so the check is cheap before a slow build.
- `pool_fetch` copies the asset's `asset.json` beside its files, and `prefab_instantiate`
  copies each library asset's `record.json`. Records are copied as stored, so the owned
  asset's record keeps `private: true` and `pool: "blocked"`, which the pool gate reads.

## Alternatives

- A credits list the game author writes by hand: drifts from the files, and an agent cannot
  tell which assets it misses. Rejected.
- A warning instead of a refusal: a shipped game without the credit a license asks for is
  the failure this package exists to stop. The fix is one call or one person's file.
- Matching records by file hash: catches a record copied beside a different file, but an
  edited texture would then fail every build. Paths decide; hashes stay in the records.

## Consequences

Projects that copied pool or library files before this change need the copy repeated (or
a declaration) before they package. The six proof games and the two made games credit every
asset from their provenance files.
