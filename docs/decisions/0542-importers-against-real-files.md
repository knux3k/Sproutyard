# 0542: Importers are tested against real-world files

Status: accepted (AST-2).

## Context

The FBX converter had only seen files written by Blender and Assimp, and the glTF loader files
the project made. Real files come from Maya, 3ds Max, MotionBuilder and many glTF writers, and
the first run over them found importer bugs that no hand-made fixture would.

## Decision

- A corpus of public files is fetched, not committed: `tools/corpus/sources.json` pins each
  source repository to a commit, `tools/corpus/fetch.py` fetches the files into a cache folder
  and writes `corpus.lock.json` (size and SHA-256 of every file; a source already fetched at
  the pinned commit is not fetched again). Sources: ufbx (about 1,000 FBX from Maya, 3ds Max,
  MotionBuilder, Blender and others), assimp's FBX test files, Khronos glTF Sample Assets (only
  model folders whose licence file lists CC0, CC-BY-4.0, MIT, Apache-2.0 or Unlicense), three
  Kenney starter kits and the Godot demo projects. No owned, paid or private file is ever a
  source (ASSETS-AND-LICENSES.md).
- `crates/engine-import/tests/corpus.rs` imports every file (FBX through the converter and the
  glTF loader, glTF through the loader) and checks: no panic, finite bounds and transforms,
  indices in range, skin weights adding to one with joints in range, finite and ascending
  clip keys of the right shape, existing materials and images. Without `SPROUTYARD_CORPUS` it
  skips; the nightly job (`.github/workflows/corpus.yml`) sets `SPROUTYARD_REQUIRE_CORPUS`,
  which also demands at least 100 files from at least 5 sources, and keeps a per-file report.
- A refusal with a sentence is allowed only when `corpus-known.txt` lists the file with its
  reason; a listed file that now imports fails the test, so the list only shrinks. FBX older
  than 2011 and the fuzzer-mutated folder (`data/fuzz`, checked for panics and invariants only)
  need no line.
- Each failure becomes a small committed fixture (`tests/fixtures/real/`, sources and licences
  in `SOURCES.md`) plus a fix. Found and fixed: binary property types `B`, `Z` and `c`; text FBX
  that is not UTF-8; ASCII non-finite numbers (`1.#INF`, `nan`; read as 0); node names with `-`;
  an embedded texture split over several strings; node parents that loop; vertex positions
  that are not finite (set to the origin, with a note).

## Not done

FBX 6.x (2010 and older, 215 files in the corpus) is refused with a sentence: reading it needs
name-based connections and `Take` animation, a design change of its own. Big-endian binary FBX
and glTF `KHR_animation_pointer` channels are also refused.
