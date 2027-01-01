# 1004: A load parses the scene once

Status: accepted

## Context

A load parsed the save's scene, joined the parts, wrote it to text, and the world build
parsed that text again.

## Decision

- `save::load`, `save::restore` and the save host hand the parsed scene to the world
  (`Sim::restore_parsed`, `Sim::begin_restore_parsed`). Both are new; no signature changed.
- `read_for_load`, `prepare_restore`, `prepare` and `prepare_with_parts` still give a
  `SimSnapshot` with the scene as text.
- A registry with scene migration steps (0696) writes the text after all, since the steps
  read the document. Entities spawn in id order either way.
- A scene that fails its check is written to text and checked again, so the error names a
  line and column as before. Only a broken load pays for it.

## Measured

A save of 15,000 entities (2.85 MB scene), release build, cloud Linux: 276 to 284 ms through
the text, 164 to 169 ms with the parsed scene. Module init is included in both.
