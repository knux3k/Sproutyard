# 0883: Medium faults from the critic notes, first batch

Date: 2026-12-24. Status: accepted. On decisions 0041, 0150, 0346, 0366, 0551, 0610, 0755, 0881.

## Problem

Eight medium findings of the whole-engine critic of 2026-12-22, most found by reading. Each
lost a person's work or let something through that a check exists to stop. Each one now has
a test that failed on the code before the fix:

| fault | test |
|---|---|
| A failed or aborted browser save transaction dropped the names it was storing; the save was never stored and the game was not told | engine-save `tests/save.rs` `names_the_page_could_not_store_are_reported_again` |
| Packages shipped the project's notes: `brief.json` with the person's prompt, `AGENTS.md`, `CLAUDE.md`, `docs/`, and provenance records with prompts and costs | engine-package `files::tests::private_notes_are_left_out` |
| A settings or bindings file this build cannot read (damaged, or from a newer build) was replaced by defaults at the next write, with no copy | engine-settings `file::tests::a_damaged_file_is_kept_when_settings_are_written`, engine-input `bindings::tests::a_damaged_file_is_kept_when_bindings_are_written` |
| `game_make` with `refresh` deleted both scenes before rebuilding them; a failing step in `custom.ops.json` left the rebuild's half and lost the person's own edits | engine-cli `tests/starter.rs` `a_failed_refresh_keeps_the_old_scenes` |
| The studio dropped the only good copy of a scene the agent left as broken JSON: no card, so no Undo | engine-studio `studio::tests::a_scene_left_broken_gets_a_card_whose_undo_restores_it` |
| `asset.unused` told the agent to delete models named with a piece (`kit.gltf#Floor#only`, what `gltf_instantiate` writes) and textures a `.gltf` names | engine-agent `tests/asset_list.rs` `pieces_and_textures_inside_a_gltf_count_as_uses` |
| The prefab operations and a blockout dry run checked with the engine's types only, so a game's own components were refused | engine-agent `tests/prefabs.rs` `a_games_own_components_go_through_prefabs`, `tests/blockout.rs` `a_dry_run_knows_the_games_own_components` |
| The pool read licence texts only under LICENSE-like names (`OFL.txt`, `EULA.txt`, `CC-BY-4.0.txt` went in unread) and took a provenance record that does not parse as not generated | engine-pool `tests/pool.rs` `odd_licence_names_and_broken_provenance_are_refused` |

## Decision

- `MemoryFolder::not_stored(names)` marks names as changed again; the page calls it (as
  `saves_not_stored`) when its transaction fails or aborts, and stores after every frame,
  also one that threw.
- `DEFAULT_EXCLUDES` adds `brief.json`, `AGENTS.md`, `CLAUDE.md`, `docs/**` and
  `**/*.provenance.json`. Credits read the provenance from the game folder, so CREDITS.txt
  still names the provider.
- Writing settings or bindings over a file this build cannot read keeps that file as
  `<name>.damaged` beside the new one (`write_replacing`'s backup).
- A refresh holds the old scene bytes until the rebuild succeeds and writes them back when a
  step fails.
- A broken scene gets a card with no rows that holds the text before; an Undo with no calls
  puts that text back.
- Asset references drop the piece after `#` (`engine_assets::piece::file_of`), and a `.gltf`
  is read for the files it names.
- Prefab operations and the blockout dry run use `registry_for` of the scene's or file's
  folder, as an edit does.
- The pool reads `OFL`, `EULA` and `CC-BY*` files as licence files, refuses any `.txt` or
  `.md` that names another licence, and counts a provenance record that does not parse as
  provider output.

## Results that change

- Packages hold fewer files; `left_out` no longer lists provenance records.
- The pool refuses assets that came with a readme naming another licence or with an OFL text.

The drift hash is unchanged.

## Left as proposals

- A refresh still replaces scenes edited with the ordinary operations when it succeeds: a
  hash guard like the CONFIG block's would ask first (size M).
- A bindings file with one input name this build does not know is still read as defaults:
  dropping only that binding changes how the file is read.
- The page does not tell the game that a save was not stored (it retries each frame).
