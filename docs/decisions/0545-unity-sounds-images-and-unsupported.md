# 0545: Unity sounds, layered and floating-point images; what is left out is counted

Date: 2026-12-14. Status: accepted. Focuses 2 (tokens), 1 (modularity), 4 (graphics).
Roadmap package AST-3.

## Context

Sounds, `.psd` and `.exr`/`.hdr` images were kept as untouched source files or skipped, and the
import report listed each skipped file separately, so a large project gave a long report with
the same reason repeated.

## Decision

- Sounds (`.wav`, `.ogg`, `.mp3`, `.flac`; `.aif` kept, not playable) are assets of kind
  `sound`: the file as it is plus `sound.json` with Unity's import settings (load type,
  compression, quality, force to mono, normalize, preload, background loading). Nothing is
  re-encoded: the engine plays these formats, and a re-encode would lose quality.
- A layered image gives its merged picture, as Unity reads it: our own reader (no dependency)
  for RGB and grayscale, 8 and 16 bits, raw or PackBits, the first extra channel as alpha. A
  picture whose pixels are all the same is flagged (saved without "maximize compatibility").
- Floating-point images keep their range in `environment.hdr` (Radiance, readable by skies)
  and get a clamped sRGB `texture.png` for materials. OpenEXR is read by the engine's existing
  decoder, now also from memory.
- The import report gains `unsupported`: one line per kind with a count and the first file it
  was seen in, for skipped files and for what converted files left out (components, curves,
  controller features).

## Focuses

Tokens: one line per kind instead of one per file. Modularity: reader and settings stay in
the import crate. Graphics: HDR range is kept where it matters.
