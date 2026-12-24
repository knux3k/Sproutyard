# 0778: Importers survive bad files, and what comes in is what the file says

Status: accepted. Amends 0018 (importing again), 0543 (Unity files), 0545 (PSD), 0551 (import
settings).

## Problem

- A few bytes of Unity YAML (`x: [}`) kept the reader in a loop for ever or ran it out of
  memory or stack; a 40-byte PSD asked for 35 TB. Neither can be caught as a panic.
- A quoted string that Unity wrapped so that a line looked like `key: value` made the whole
  prefab or scene unreadable. A bracket inside a plain string swallowed the lines after it.
- A glTF node below itself hung the loader, also in a running game.
- `scale` and `up_axis` in the import settings moved the vertices but not the placement of the
  nodes, so the parts of a centimetre or Z-up file stood in the wrong places. A file read node
  by node (`gltf_instantiate`) was right, so the two disagreed.
- URP materials with a metallic map came in fully rough: their smoothness was multiplied by
  `_GlossMapScale`, which URP saves as an unused 0.
- Importing a file again after its missing texture or buffer was added changed nothing, as the
  id comes from the main file alone.

## Decision

- YAML: at most 64 levels of blocks and of brackets; an entry of no characters is an error.
  Inside an open quote every line is text. Only a value that starts with a bracket or a quote
  opens one.
- PSD: at most 56 channels, the format's limit, and the file must hold the bytes a size asks
  for before memory is set aside.
- glTF: the node graph is checked once where every file is opened. A node with two parents or
  below itself is refused; the format allows neither.
- Import settings: with the matrix C on the vertices, a node placed by L is placed by
  `C L C^-1`, in the model, its rig, its pieces and its box.
- Unity smoothness: URP uses `_Smoothness`, HDRP none, the built-in shaders `_GlossMapScale`.
  A material whose smoothness is in the base texture's alpha gets a note.
- Importing again compares the files it would write with the record's hashes and writes the
  asset again when they differ, under the same id. It keeps the library's copy when the new one
  lacks what that one has, or when the same main file came from another path; the report says so.

## Alternatives

- Taking a shared node once, or once per parent: which one a file means is not known, and two
  parents per level double the work each level.
- An id from all files: every changed texture would make a new asset and strand the scenes
  that use the old one.

## Consequences

- Models with `scale` or `up_axis` and moved nodes look different: as `gltf_instantiate`
  already placed them. A scene that made up for the fault by hand needs that taken out.
- Library assets are renewed by the next import of their source.
- Proof: tests beside each reader, `node_space.rs` and `importing_again_after_a_dependency_
  changed_updates_the_asset`.
