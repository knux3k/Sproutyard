# Real-world FBX fixtures (AST-2, decision 0542)

Each file was a failure of the importer against a file other people wrote (found by the corpus
run, `tools/corpus/`), kept small so the fix has a test that needs no network. Sources and
licences (the repository's own, test data included):

| File | Source | Licence | What it broke |
| --- | --- | --- | --- |
| `assimp_box_c_array.fbx` | assimp `test/models/FBX/boxWithUncompressedCTypeArray.FBX`, commit e1380658 | BSD-3-Clause | binary `c` byte arrays |
| `maya_audio_7500_binary.fbx` | ufbx `data/maya_audio_7500_binary.fbx`, commit 29903ab5 | MIT or public domain | binary `Z` one-byte numbers |
| `maya_anim_extrapolation_7700_ascii.fbx` | ufbx `data/maya_anim_extrapolation_7700_ascii.fbx` | same | ASCII node names with `-` (`Pre-Extrapolation`) |
| `cube_nan_7400_ascii.fbx` | ufbx `data/synthetic_cube_nan_7400_ascii.fbx` | same | ASCII `1.#QNAN` and `1.#INF` numbers |
| `latin1_text_7700_ascii.fbx` | ufbx `data/synthetic_unicode_error_identity_7700_ascii.fbx` | same | ASCII text that is not UTF-8 |
| `texture_split_7500_ascii.fbx` | ufbx `data/synthetic_texture_split_7500_ascii.fbx` | same | embedded texture split into several strings |
| `node_cycle_7700_ascii.fbx` | ufbx `data/synthetic_node_cycle_fail_7700_ascii.fbx` | same | node parents that loop (no root, nothing drawn) |
