# 0559: Results prepared at build time, found by the hash of their input

Date: 2026-12-14
Status: accepted (roadmap package AST-12)

## Decision

1. A pack holds prepared results beside the game's files: entries of kind `Prepared` named
   `<what>/<key>`, where the key is the SHA-256 of what the result is made from
   (`engine_host::pack::key`). A loader asks `engine_host::files::prepared(what, key)` before
   making a result itself; without a mounted pack the call is one atomic load.
2. The results are made by the very functions the loaders call, so a packed game draws and
   runs on the same data as a loose one, and an input that changed after the build simply
   misses and is made at run time:
   - `mesh`: a model part's vertex-cache order and its reduced levels of detail (decision
     0080), keyed by its indices and positions (`engine_render::prepared`);
   - `mips`: a texture's mip chain (decision 0280), keyed by its texels, size, colour space
     and how its material uses it (`engine_assets::mips::chain_prepared`);
   - `bc7`: its BC7 blocks (decision 0283), the same bytes and key as the per-user texture
     cache (`engine_assets::compress::compress_cached`), found in the pack before that cache;
   - `js`: a script's JavaScript, imports and line table (`engine_script::strip`), keyed by
     its source and the engine version. The module name is not in the key: the output does
     not depend on it (tested), and one file has another name from each scene's folder.
3. `package_build` prepares every model and script of the game (`engine_agent::package::
   prepare`); a model that does not load or a script that does not strip refuses the build
   with `package.pack`. Prepared data is presentation (models) or equal to what the loader
   makes (scripts): no state hash can change.
4. Not prepared: images used outside models (sprites, terrain, decals), vertex buffers in the
   renderer's layout (built at upload, cheap), shaders and GPU pipelines (the driver compiles
   them for the player's own GPU; see the open question under AST-12).

## Why

A player's first start decoded, reduced, filtered and block-compressed every texture and mesh
itself; BC7 encoding alone takes seconds per large texture. Keying by input hash means no
bookkeeping to keep a pack and its files in step, and a wrong or damaged prepared result is
never used: a key that does not match is not found, and bytes that do not parse are ignored.

## Focuses

Performance: the measured first start of a textured scene (PR of AST-12). Modularity: each
subsystem owns its kind, and a new kind is one name and two functions. Context: nothing new
for an agent to learn; it is under `package_build`. Graphics: identical pictures.
