# 1000: The game mesh sync is skipped while nothing it reads has changed

Status: accepted (2027-01-01).

`Renderer::sync_game_meshes` walked the uploaded versions, built the set of drawn names and
looked each one up, every frame. With hundreds of game meshes drawn that is pure bookkeeping.

The renderer now remembers what the last complete sync saw and returns early while all of it
holds:

- the mesh store is the same map (held weakly, so the next `set` or `remove` writes a new
  address without copying the map);
- the model cache has not been borrowed mutably since (`ModelCache::changes`: inserts,
  removals, trims, clears for level of detail or texture compression, shapes added in place);
- occlusion culling is still on or off (decision 0964's hiding shapes);
- the entity draws and the bulk draws name the same assets in the same order.

A sync that leaves uploads for a later loading step is not remembered. `ensure_model` also
asks whether a name is a game mesh before looking it up.

A frame whose drawn names change does the full sync, as before. Splitting it further (upload
only the new names) was not done: measure a game that streams meshes first.

## Proof

Measured, release, headless, software GPU: 2,660 stored meshes, 730 drawn by entities, two
eyes. No GPU time is claimed.

| | before | after |
|---|---|---|
| The sync, unchanged frame | 0.25 to 0.33 ms | 0.005 ms |
| Record, unchanged frame | 1.9 ms | 1.6 ms |
| The sync, a name added or gone every frame | 0.28 ms | 0.28 to 0.33 ms |

Test: `the_sync_is_skipped_until_a_mesh_a_name_or_a_model_changes` in
`crates/engine-render/src/renderer/game_mesh.rs`.
