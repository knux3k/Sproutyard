# 0629: Mods as pack files, laid over the game without unpacking

Date: 2026-12-16. Status: accepted (package SHP-7, part "pack files"). Focuses 1 (modularity),
2 (context), 3 (performance), 4 (agent use).

## Context

Decision 0619 made a mod a folder; mods as one file waited for the pack format (decision 0558,
AST-12). A player installs, copies and shares one file more easily than a folder of hundreds,
and a pack checks its own bytes. A pack was, until now, only read by the binary built with it,
so its format carried no promise; a mod pack is written by one engine version and read by later
ones.

## Options

1. Unpack a mod pack into a temporary folder at start and lay that folder: no change to the
   file layer, but every start copies up to 512 MiB to disk and back.
2. Lay the pack itself: the file layer's laid roots become folders or packs, and a read of a
   mod's file reads its blob from the pack, as a mounted game pack does.

## Decision

Option 2.

- **File.** `<mods folder>/<id>.pack`, beside the folder form `<mods folder>/<id>/`. The pack
  holds `mod.json` and the mod's files as file entries, named as in the folder. In one mods
  folder a folder of the same id wins over a pack; the player's data folder is still looked at
  before the game's.
- **Same checks, same id.** A pack is checked as a folder is (decision 0620: manifest, size
  bounds, no native code, WebAssembly imports, reserved files, what it may replace, patches),
  and every blob's SHA-256 is compared with the pack's table while it is read. The mod's hash
  is made the same way from names and bytes, so a mod as a pack and as a folder has the same
  content id, and peers may hold either. A pack that does not open, is damaged, or holds
  prepared entries (only a game's own pack holds those) is refused with `mods.pack`.
- **Laid, not unpacked.** `engine_host::files::lay_mod_layers` takes `Layer::Folder` or
  `Layer::Pack`; `lay_mods` keeps its folder-only form. The pack opened for the check is the one
  laid, so the bytes checked are the bytes read; every read still checks the blob's CRC-32.
  Confinement (decision 0619) is unchanged: names are matched inside the game folder, and a
  pack holds no links.
- **Making one.** Operation `mods_pack` checks a mod folder as the game would take it and
  writes `<id>.pack` (default: `build/mods/<id>.pack` under the game folder). The same files
  always give the same bytes (decision 0558's sorted, content-hashed layout).
- **Promise.** A mod pack is a format players keep, so the pack format joins the compatibility
  promise: a reader keeps reading version 1, and `tests/frozen/` holds a version 1 mod pack.

## Consequences

- Modularity: one more kind of laid root, nothing new for loaders. Context: one operation.
  Performance: no copy at start; one checked read per file at start (as for folders), then
  blob reads. Graphics: none.
- A new pack version must still read version 1 (a game pack and a mod pack share the reader).
- Not done: an in-game mods menu, installing a pack from inside a game.
