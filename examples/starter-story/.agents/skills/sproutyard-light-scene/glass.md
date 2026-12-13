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
thickness: 0.8, tint: pale green}`; frosted panel `{refraction: 1.2, blur: 0.7}`.

Limits: a surface that reads the scene shows only the opaque world through it, not another
see-through surface behind it (use `crossing` for those). `crossing` surfaces do not bend,
blur or tint. Skinned models and game shaders keep plain alpha; cut-outs and crowds do not
count as geometry for `fade` and bending.

Cost: on frames with a `SeeThrough`, one depth-only pass of the opaque models, a copy of
the scene and, with `crossing`, one more pass and a full-screen blend. Both eyes then draw
in two passes. Without one nothing is spent.

## Water

Component `Water` on a see-through `primitive:plane` scaled to the pool (WLD-5, decisions
0433, 0434) replaces `SeeThrough` there: colour by depth, moving ripples, sky and probe
reflections, refraction of what is below, foam where geometry comes near the surface, and
the surface seen from below. `Water: {}` is a usable lake. Fields: `shallow` (tint of what
is seen through), `deep` (colour of deep water and of the fog under it), `clarity` (metres
until about a third of the light from below is left), `refraction`, `waves` (0 to 1),
`wave_size` (longest ripple, m), `wave_speed` (m/s), `foam` (m), `under_fog` (density while
the camera is in the body; 0 keeps the scene's fog), `depth` (how far the body reaches down).
Give the plane a dark `base_color` with alpha about 0.5 and `roughness` about 0.05. What
floats is separate: put a `FluidVolume` box where the water is (top at the surface). Limits: ripples bend an upward surface; on a fluid field
(`FluidSurface`) the shading is not applied yet; several cameras share one under-water fog.
