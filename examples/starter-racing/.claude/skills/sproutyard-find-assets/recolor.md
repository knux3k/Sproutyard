# Recoloring art for free

When the art you have is the wrong color (placeholder dots, a CC0 sprite or model in the
wrong palette), recolor it with `recolor_asset`. It needs no provider and costs nothing.
Try it before generating anything.

```
sproutyard op recolor_asset '{"path":"art/frog.png","out":"art/frog_green.png","hue":90}'
```

| Want | Input |
| --- | --- |
| Shift every color around the wheel | `"hue": 120` (degrees, -360 to 360) |
| Mute or punch up | `"saturation": 0.5` or `1.5` |
| Darker or lighter | `"value": 0.7` |
| One color, light and dark kept (a pink cat) | `"colorize": "#ff6fa5"` |
| Exact placeholder colors to a palette | `"swap": [{"from":"#0000ff","to":"#3a9e3a","tolerance":8}]` |

- Works on `.png`, `.gltf` and `.glb`. `out` keeps the file kind and may equal `path`.
- `swap` is tried first for each pixel or material color; a swapped one skips the other
  changes. Transparent pixels (alpha 0) are left alone, alpha is never changed.
- A model's color comes from its material factors, changed here. A material that uses a color
  texture is counted in `textured_materials`: recolor that texture's PNG too. The result
  `note` says so.
- Look at the result (`observe_look`, `editor_view`) before you keep it.
- Licenses: the new file has the license of its source. Keep the source's license file with
  it, and a recolor of an owned asset stays private (never into the CC0 pool).
