# 0625: Data packs: load order from rules, field patches, a conflict report, packs in saves

Date: 2026-12-13. Status: accepted (package SHP-11). Focuses 1 (modularity), 2 (agent use),
3 (performance).

## Context

SHP-7 (decisions 0619, 0620) lays mods over a game in the player's order, whole files only,
the last one winning without a word. Players with several packs need the same order on every
machine, packs that change a few fields of the game's data without replacing whole files,
a report of what collides, and saves that know which packs made them.

## Decision

- **Manifest rules.** `mod.json` (still version 1; older engines ignore the keys) may hold
  `game_versions` (dotted prefixes of the game's version: `package.version_name`, else the
  project's `version` as `N.0.0`; `1` fits `1.4.0`, not `10.0.0`), `needs` and `after` (pack
  ids). A pack that fits no listed version is refused with `mods.game_version`.
- **Load order.** Computed, never the player's list: a pack loads after what it `needs` and
  after the active packs it names in `after`; among the packs free to load, the smallest id
  first. A pack whose need is not active is refused with `mods.needs`, and in turn every pack
  needing it; packs caught in a loop of rules (or waiting on one) with `mods.cycle`, naming
  the loop. The game starts with the rest. The content id (0620) follows this order.
- **Patches.** `patches/<name>.json` in a pack (`sproutyard.patch`, version 1): a game `file`
  and `ops`, each `add`, `set` or `remove` at a JSON pointer whose list parts may be
  `key=value` (the row whose `key` is `value`) or `-` (the end, add only). A game lists the
  files packs may patch under `mods.tables` (names, or folders ending in `/`), as it lists
  `mods.replace`. Patches apply in load order to the file as the packs before left it; a pack
  that holds the whole file starts it over. The results are written to a folder in the run
  folder, laid above every pack. Any file kind may be a table: scenes and prefabs must still
  read as scenes and prefabs, any other table must fit `<table>.schema.json` beside the game's
  table when there is one (a small part of JSON Schema: `type`, `properties`, `required`,
  `additionalProperties: false`, `items`, `enum`, `minimum`, `maximum`). A patch that does not
  fit refuses its pack (`mods.patch`), and the tables stay as they were.
- **Checks at load, without a registry.** Each pack's scenes and prefabs must read as such and
  its other `.json` files as JSON (`mods.bad_file`, naming the file and the reader's code).
  `mods_check` checks more, as the game's own files: scenes and prefabs against the game's
  types (patched scenes too), and scripts through the script check with the packs laid. With
  no list it checks every installed pack.
- **Conflicts.** Two or more active packs holding one file (not their `LICENSE.md` or
  `README.md`, which never count as replacing either), or setting, adding (a list row by its
  `id`) or removing at one path of one table: the report names the file, the path, the packs
  in load order and the winner, the last. Rows added without an `id` never collide. Paths are
  compared as written: one row named by index in one pack and by `id=` in another is not seen.
- **Operations.** `mods_order` and `mods_check`; `mods_list` now counts patches.
- **Settings screen.** While a set is laid, the settings host adds `{setting:mods.active}`,
  `{setting:mods.conflicts}` and `{setting:mods.refused}` (each `none` without mods); the menus
  kit has a `mods` page that shows them (`menu.page.mods`).
- **Saves.** The laid set is recorded process-wide (`engine_host::packs`, as the laying is). A
  save's header gets `packs` (`id@version`, load order), absent without mods so those saves are
  unchanged. A load refuses a save whose packs are not all active in those versions
  (`save.packs`, answer `-8`, naming each), and the slot list marks such a slot as not loading.
  Packs active now that the save lacked are allowed.

## Rejected

- The player's list as the order: two players listing the same packs differently would see
  different winners, and sessions compare content ids built in order.
- RFC 6902 JSON Patch as is: its list indexes move when another pack adds a row, so two packs
  touching different rows would not both apply.
- Checking components and scripts at load: the hosts would need the agent's registry and
  script checker. The load check is the cheap one; `mods_check` is for authors and agents.

## Consequences

- Modularity: the mods crate gains three small modules (order, patch, schema); no component
  or resource changes; the save and settings crates read one process-wide list.
- Performance: all at load (patches walk each changed table once); nothing per tick.
- Agents: every refusal has a code and a file; the conflict report is data.
- Not done: patched tables are rewritten as pretty JSON (formatting differs from the game's
  file); no per-player override of the order; a pack's own data folder in a player's data
  folder is not searched by `mods_check` (it looks at the game's `mods` folder).
