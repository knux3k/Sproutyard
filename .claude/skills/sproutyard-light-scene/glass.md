# Glass, water and crossing panes

A see-through model (glTF material `BLEND`, or a `Material` whose `base_color.a` is under 1)
draws with plain alpha, farthest first. Component `SeeThrough` beside it makes it read the
scene behind it (REN-9, decisions 0395 and 0396):

| Field | Range | What it does |
| --- | --- | --- |
| `refraction` | 1 to 3 (1 straight; glass 1.5, water 1.33) | bends what is behind |
| `thickness` | 0 to 100 m | how far behind the surface the bent ray is measured: more bends further |
| `blur` | 0 to 1 | frosted glass |
| `tint` | colour | light passing through (white keeps it) |
| `fade` | 0 to 100 m | fades the surface in from where it meets geometry: water at a shore, a fog card in a floor |
| `crossing` | bool | order-independent blend for panes, leaves or smoke cards that cross |

The surface's alpha says how much of its own lit colour covers what is behind: clear glass
about 0.1, dirty glass 0.3. Low `roughness` keeps its highlights sharp.

Recipes: window `{refraction: 1.5, thickness: 0.1}`; glass ball `{refraction: 1.45,
thickness: 0.8, tint: pale green}`; frosted panel `{refraction: 1.2, blur: 0.7}`; shallow
water on a plane `{refraction: 1.33, thickness: 0.2, tint: blue-green, fade: 0.6}`.

Limits: a surface that reads the scene shows only the opaque world through it, not another
see-through surface behind it (use `crossing` for those). `crossing` surfaces do not bend,
blur or tint. Skinned models and game shaders keep plain alpha; cut-outs and crowds do not
count as geometry for `fade` and bending.

Cost: on frames with a `SeeThrough`, one depth-only pass of the opaque models, a copy of
the scene and, with `crossing`, one more pass and a full-screen blend. Both eyes then draw
in two passes. Without one nothing is spent.
