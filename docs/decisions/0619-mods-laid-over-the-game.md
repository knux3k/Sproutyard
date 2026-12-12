# 0619: Mods: folders with a manifest, laid over the game in the player's order

Date: 2026-12-12. Status: accepted (package SHP-7). Focuses 1 (modularity), 2 (safety for
players), 3 (performance), 4 (agent use).

## Context

Players want to add levels and art to a shipped game, and a game should decide what a mod
may change. The file layer (decision 0563) already lays folders over a game folder, and
every loader reads through it, so a mod needs no loader of its own. What was missing: a
manifest, a per-player choice and order, a game's rules, refusal with a code, and keeping a
mod's reads inside the game. Mods as pack files wait for AST-12.

## Options

1. A mod patches the game's files (JSON patches, merges): powerful, but needs a patch
   language and conflict rules now; SHP-11 owns those.
2. A mod is a folder that adds files and replaces whole files the game allows, laid over
   the game in the player's order; the last one wins.

## Decision

Option 2, in a small crate `engine-mods`.

- **Folder.** `<game>/mods/<id>/` or `<data>/mods/<id>/` (the player's data folder, looked
  at first), with `mod.json`: format `marionette.mod`, version 1, `id` (equal to the folder
  name), `title`, optional `mod_version`. Unknown keys are ignored, so SHP-11 can add load
  order rules and patches.
- **Opt-in.** A game takes mods only with a `mods` section in its `marionette.json`;
  `mods.replace` lists the files or folders (ending in `/`) a mod may replace. Anything else
  a mod holds must be new. `marionette.json` and `game.package.json` are never laid.
- **Choice.** The per-player setting `mods` (a new kind, a list of names, at most 32) gives
  the enabled mods in load order. Hosts read it: packaged play, `scene_run` and `run` with
  `--settings`, and netplay host and join.
- **Refusal.** A mod that breaks a rule is left out with a diagnostic (`mods.*` codes); the
  game starts without it. Links, more than 4,096 files, 512 MiB or 16 folder levels are
  refused.
- **Confined reads.** While mods are laid (`files::lay_mods`), every read through the file
  layer must stay inside a game folder that has them (`mods.outside`, an I/O permission
  error otherwise), and links in mod folders are not followed. A game without mods lays
  nothing, so nothing changes for it.
- **Content id.** `mods1:` and SHA-256 over each active mod's id and the hash of its files
  (name and SHA-256 of the bytes); empty without mods. Decision 0620 uses it for sessions.
- **Agents.** `mods_list` shows what a game allows, what is installed, what a settings file
  enables in order, why any is refused, and the content id.

## Consequences

- Modularity: one crate, no field added to a component or resource; the loaders are
  unchanged. Safety: what a mod may replace is the game's choice, and reads stay inside the
  game. Performance: checking hashes every file of the enabled mods once at start; reads
  pay one prefix comparison while mods are laid. Agents: one listing operation, every
  refusal has a code.
- Confinement is process-wide while mods are laid, because an absolute name cannot be tied
  to one game. Tools that read other folders do so with no mods laid.
- Not done yet: pack files (AST-12), load order rules, patches and a conflict report
  (SHP-11), an in-game menu for the setting.
