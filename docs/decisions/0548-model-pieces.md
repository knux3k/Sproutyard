# 0548: One piece of a glTF file as a model

Date: 2026-12-10. Status: accepted. Package AST-5. Focuses 1 (modularity), 2 (context), 3
(performance).

## Context

A `Model.asset` drew a whole file. Kit files (many walls, doors and props in one `.glb`) and
levels laid out in a modelling tool could not be used piece by piece without splitting the
file outside the engine.

## Decision

- `Model.asset` may name a node after `#`: `kit.glb#Wall` draws that node and every node
  below it; `kit.glb#Wall#only` draws the node's own meshes and none of its children;
  `kit.glb#@3` names node 3 of the file (nodes without a name, or with a name another node
  also has). The string stays one field, so no component changes and every hash stays.
- The piece is drawn in the node's own space: the node's place in the file is taken off
  (each part's transform is multiplied by the inverse of the node's rest matrix), so it sits
  at the entity's origin like a single-object file. The file's import settings (decision
  0551) apply to its vertices as they do for the whole file.
- One loader: `engine_assets::load_model` splits the string (`piece::split`), loads the file
  as before and cuts the model down (`piece::pick`); `load_bounds` reads only the piece. So
  the renderer, colliders (`ConvexHull`, `TriMesh`, `ConvexParts` with a piece as `model`),
  editor picking and every operation that loads a model take pieces without code of their
  own. The renderer caches by the whole string, so two pieces of one file are two cache
  entries and the file is decoded once per piece (kits hold small pieces; a shared decode
  is a later speed-up if a profile asks for it).
- Hot reload reloads a piece when its file changes (`AssetChanges::reloads_model` compares
  the part before `#`); the lint for missing files checks that part; packaging already
  matched by file name.
- A piece never animates: it carries no rig, and skinned meshes are left out of it with a
  note (the whole file animates as before). A node that has no mesh below it is an error that
  names the node; a name that is not in the file is an error that lists the first names.

## Rejected

- A separate `ModelPiece` component: one more component for every reader to know, for what
  one string already says.
- Splitting kit files into one file per piece at import: doubles the files on disk and
  loses the file as the unit an artist exports.

## Focuses

Modularity: every consumer of models takes pieces through the one loader. Context: the
syntax is one line in a skill page. Performance: unchanged for whole files; a piece decodes
its file once when first drawn.
