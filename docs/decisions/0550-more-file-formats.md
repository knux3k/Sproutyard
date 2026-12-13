# 0550: More image formats and quantised meshes

Date: 2026-12-13. Status: accepted (package AST-6). Focuses 1 (modularity: each format is a
cargo feature of `engine-assets`, one module `formats.rs`), 2 (limited context: errors name the
format and the feature), 3 (performance: KTX2 and JPEG shrink files on disk; quantised meshes
shrink glTF buffers), 4 (graphics: no change to what is drawn).

## Context

`load_image` decoded PNG only. A game could not use a JPEG photo, a WebP sprite sheet or a KTX2
texture, and a glTF file saved with `KHR_mesh_quantization` was refused by the `gltf` crate
with a bare "Unsupported extension".

## Decision

- `load_image` reads the file's first bytes, never its name (`formats::sniff`): PNG, JPEG, WebP
  and KTX2. Every format past PNG is a cargo feature of `engine-assets` (`jpeg`, `webp`,
  `ktx2`), on by default. A build without one answers a file of that format with a sentence
  that names the format and the feature, not a PNG error.
- Decoders: `zune-jpeg` (already in the tree through the `gltf` crate's image decoder; its SIMD
  paths use `unsafe`, which we do not write and do not add a second copy of), `image-webp`
  (safe Rust, lossy and lossless, alpha; the first frame of an animation), `ktx2` (container
  parser) with `texture2ddecoder` (BC1, BC3, BC7 block decoding, no `unsafe`). All carry
  MIT or Apache-2.0 licences; TLS-13's `dependency_licenses` test passes.
- Every decoder is bound before it allocates: at most 2^26 pixels (8192 x 8192), JPEG sides at
  most 32,768. KTX2: one 2D image, level 0, no supercompression (zstd, zlib and BasisLZ are
  refused with the scheme's name), pixel formats R8, R8G8, R8G8B8, R8G8B8A8, B8G8R8A8 and BC1,
  BC3, BC7. Block formats are decoded to RGBA8 on the CPU, so the renderer needs no new path;
  uploading the blocks as they are is left for a later package (the `compress` feature already
  makes BC7 for model textures).
- Colour space follows the format name (`_SRGB` or not); a sidecar `.import.json` still wins.
- glTF `KHR_mesh_quantization` (feature `quantized`, on by default): positions, normals and
  texture coordinates in 8 and 16-bit integers, normalized or not, read by `quant.rs` with
  every offset checked. Floats and sparse accessors keep going through the `gltf` crate's own
  reader. The extension is taken off the list the `gltf` crate validates because this crate
  reads it. Without the feature, such a file is refused with a sentence naming the feature.
- Compressed meshes (`KHR_draco_mesh_compression`, `EXT_meshopt_compression`) and compressed
  textures in glTF (`KHR_texture_basisu`, `EXT_texture_webp`) are not read: no safe-Rust decoder
  fits. A file that requires one is refused with its name and what to export instead.
- The asset list, `asset_check` and hot reload know `.jpg`, `.jpeg`, `.webp` and `.ktx2`; the
  pixel size comes from the file header (`inspect::image_size`, at most 64 KiB read).

## Not done

KTX2 mip chains, arrays, cube maps and 3D textures; quantised morph targets and skin weights
(only positions, normals and texture coordinates are read); animated WebP frames; JPEG
progressive/CMYK checks beyond what `zune-jpeg` does; model textures in glTF in WebP or KTX2.

## Rejected

A C decoder (`libwebp`, `libktx`): needs the owner's review and a build tool chain. The
`image` crate as a front: pulls every codec in. Writing a BC7 decoder here: `texture2ddecoder`
is safe and small.
