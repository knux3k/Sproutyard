# 0563: One file layer for a game's files, keyed by game folder

Date: 2026-12-07
Status: accepted (roadmap package AST-15)

## Decision

1. Every loader of a game's own files reads through `engine_host::files`: `read`,
   `read_to_string`, `open` (streamed music), `size`, `exists`. That covers scenes, added
   scenes, scene changes, prefabs, sprite atlases, images, height maps, HDR and EXR images,
   glTF models with their buffer and image files, rigs, bounds, sounds, streamed music, fonts,
   game shaders, the sky shader, animation graphs, action maps, input files, scripts, script
   imports and jobs. `crates/engine-host/tests/loaders_use_the_file_layer.rs` greps the loader
   crates for every other way to open a file; the few reads of something that is not a game
   file (the texture cache, the player's key bindings, per-user folders, the project marker,
   an OpenXR runtime manifest) are listed there with why.
2. Roots are laid over a game folder with `files::lay_over(game_folder, &[folders])`, bottom
   first, last on top. A loader keeps asking for `<game folder>/<name>`; the topmost folder
   that holds `<name>` serves it, so a laid folder replaces a file or adds one. `files::which`
   says which root a file came from, `files::roots` lists them.
3. The table is keyed by game folder, not one process-wide list: several games in one process
   (tests, the agent, the studio) each keep their own roots, and nothing has to be passed
   through every loader's arguments.
4. With nothing laid anywhere, a read costs one atomic load and one uncontended lock more than
   `std::fs::read`: what loaders read and how fast they start is unchanged.
5. `files::read_later` reads on one of two reader threads (a queue of at most 256; one more is
   read at once on the caller's thread). At most 64 files are open through the layer at once;
   one more waits up to 10 s, then fails with an error rather than exhausting handles.
6. glTF files are read through the layer too: the document and every buffer file it names are
   read here, data URIs and the binary chunk go to the `gltf` crate as before, and an image in
   its own file is handed to the `gltf` crate as one more buffer view, so it decodes the pixels
   exactly as `gltf::import` did.
7. `engine-core` may depend on `engine-host` (the crate map said "no other engine crate").
   `engine-host` depends on no engine crate, so there is no cycle, and core needs it because
   it loads scenes, prefabs and atlases.

## Why

Mods (SHP-7) lay folders over a game; streamed worlds (WLD-11) load cell files off the frame;
packed data (AST-12) adds pack and memory roots. All three need the loaders to have one door.
A key per game folder keeps that door out of every loader's signature, which keeps the change
small and the context an agent reads small.

## Rejected

- A `Files` handle passed to every loader: touches every loader signature and every caller
  for no gain while one game runs per folder.
- One process-wide root list: tests and tools that run several games at once would see each
  other's roots.
- Matching paths through the disk (`canonicalize`): a disk call per read and it fails for a
  file only a laid folder has. Paths are matched by their words; a game folder reached through
  a symbolic link is not seen as the same folder.

## Not done yet

- Pack files and memory roots (AST-12), the user-facing mod folders, their order and their
  hash in saves and sessions (SHP-7, SHP-11).
- Hot reload watches the game folder only; a change inside a laid folder is not picked up
  until the file is loaded again.
- Scene edits through operations change the file in the game folder, never a laid copy.
