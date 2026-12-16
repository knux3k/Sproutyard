# 0754: A glTF attribute accessor must have the dimensions its meaning needs

Date: 2026-12-16. Status: accepted. Focuses 1 (modularity), 3 (performance). Found by the
nightly hostile-input run (engine-assets, 2026-12-14 and 2026-12-16).

## Context

The fixture `accessor-read-past-buffer.glb` has a POSITION accessor of type `VEC2`. The `gltf`
crate's reader steps by the accessor's own record size but yields three floats per item, so it
reads past each record. A debug build panics on that (the guard turns it into an error), a
release build, which the nightly run uses, reads the neighbouring bytes and loads a wrong model.
So `found_files_are_refused_not_panics` passed in the gate and failed at night.

## Decision

`quant::attribute` refuses an accessor whose dimensions are not `VEC3` (positions, normals) or
`VEC2` (texture coordinates), before any read, in every build. The error names the semantic.

## Consequences

The fixture is refused with a sentence in debug and release. No valid file changes: a valid
file already had these dimensions.
