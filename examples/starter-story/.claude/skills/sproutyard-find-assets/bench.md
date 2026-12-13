# Look at, compare and judge a model

Before a model goes into a scene, look at it alone. Nothing needs to be set up.

## Measure

`sproutyard op asset_stats '{"path": "art/crate.glb"}' --json` gives triangles and vertices
(per part, per detail level), materials with texture sizes, bounds in metres, vertex
colours, bones and clips, draws, a GPU memory estimate and the verdict. Faults have codes:

| Code | Means | Fix |
| --- | --- | --- |
| `asset.normals_flipped` | faces wound against their normals | recalculate normals outside, export again |
| `asset.texture_missing` | a texture file the model names is not there | copy it beside the model, or fix the path |
| `asset.lod_heavier` | a `_LOD<n>` level has as many triangles as the one before | export the levels again |
| `asset.size_unusual` | longer than 100 m or under 1 cm | export in metres, or `scale` in `<file>.import.json` |

A model ten times too large is not a fault the numbers can know: look at `bounds` and at the
pictures.

## Look

`asset_view` draws the model in a fixed studio: one sun, a ground grid of 1 m squares and an
orange bar 1 m tall beside it, so size reads off the picture. `shot` is `front`, `side`,
`top`, `three_quarter`, `turntable` or `sheet` (default: all four, then eight turns).
`mode` is `lit`, `unlit`, `wireframe`, `normals` (a flipped face shows in the opposite
colour), `vertex_colours` or `uv_checker` (stretched or broken squares show bad UVs). `lod`
draws one detail level. Read the PNG it names; `size_m` is the framed size.

## Compare two versions

`asset_compare` with `a` (older) and `b` lists what changed under `compare.*` codes
(`compare.bounds`, `compare.triangles`, `compare.materials`, ...) and writes a difference
image per shot; `"images": false` skips drawing. `same: true` means nothing changed.

## Verdicts

An agent writes `rejected` or `needs_work` with a note: `asset_verdict`. Only a person
approves: never try to write `approved` (every write of it is refused). A verdict holds for
one version of the file; a changed file needs a new one. `asset_list` with `verdict`
(`approved`, `rejected`, `needs_work`, `none`) filters by it.

## With a person

`sproutyard view art/crate.glb` opens the same studio in a window: drag to turn, wheel to
zoom, keys 1-6 for the modes, L for detail levels, F, S, T, Q for shots; Y approves, N
rejects, U needs work. It reloads when the file changes. While it is open,
`asset_view_control` sets its model, `mode`, `shot` or `orbit` and reads back what it shows;
draw the same picture with `asset_view` and that `orbit`.
