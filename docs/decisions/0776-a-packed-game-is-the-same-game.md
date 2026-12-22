# 0776: A packed game finds every file a loose one does

Status: accepted. Amends 0560 (packs), 0563 (file layer), 0594 (device check), 0619 and 0625 (mods).

## Problem

A package keeps its files in `game.pack` by default. Code that asked the disk for one of them
got "not there", and most of it took that as an answer:

- World cells: a missing cell file is an empty cell, so a packaged large world was empty past
  its entry scene, with no error. Its far views were missing too.
- String tables: `Library::open` listed the folder on disk, found none, and the game showed its
  text keys.
- A fluid scene with its own types file was refused.
- Mods: a mod that replaced a packed file counted as one that adds a file, so `mods.replace`
  was not asked; patches of packed tables were refused, and their schema was not found. Mods
  shipped in the game's own `mods/` were not found at all.
- `device-check` looked for a camera in the scene, could not read it, left the picture out and
  passed. Replays and crash folders of a packed game hashed an empty scene.

The guard for this (`loaders_use_the_file_layer`) lists the crates it reads, and the crates
added since were not on the list.

## Decision

- All of these read through `engine_host::files`.
- New there: `list(dir)`, the names of the files in a folder from every root, and `own_exists`
  and `own_read`, the game's own copy of a file without what is laid over it. Mods are judged
  against the game's own copy, so a mod that is on already is not judged against itself.
- Files under `mods/` stay loose beside the pack, as the player's mods folder is loose.
- `device-check` fails when it cannot read the entry scene, and its report says `render: ran`
  or why it was skipped.
- The guard reads the cells, fluid, language, navigation, path, scatter, terrain, timeline,
  weather and ask crates as well.

- Beside this: the local store of achievements and cloud files skips a write of bytes that are
  there already. The flush to disk added in 0769 made a game that stores every tick wait for
  the disk each time, and the Windows test `a_dead_server_never_blocks_the_game_thread` fail.

## Alternatives

- Ship packages loose: slower to start, and the bug stays for whoever packs.
- A missing cell file as an error: an empty cell has no file by design (sparse worlds).

## Consequences

- Packages made before this must be built again to get their cells and tables back.
- Proof: `packed_game.rs` runs a game of cells, fluids and a world recipe loose and packed to
  the same state hashes; `mods.rs` judges mods against a mounted pack.
