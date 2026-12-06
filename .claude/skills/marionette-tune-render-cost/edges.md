# Edge quality: cut-outs, highlights and FXAA

One optional resource smooths what multisampling alone leaves jagged (REN-2, decisions 0383
and 0384). Each field works only where it can help, so leave it on for every preset:

```bash
marionette op resource_set '{"scene":"s.scene.json","resource":"AntiAliasing","value":{"post":true,"cutouts":true,"specular":1.0}}'
```

| Field | Works when | Does |
| --- | --- | --- |
| `cutouts` | the frame multisamples (`--msaa 4`, windows by default) | cut-out materials (alpha mode MASK: leaves, fences, hair) get soft edges from their alpha (alpha to coverage) instead of a hard cut |
| `specular` 0 to 4 | always | raises roughness where the normal changes within a pixel, so small or curved shiny things stop sparkling; 1 is the usual strength |
| `post` | the frame does not multisample (1x, the `low` preset) | one FXAA pass over the world picture; sprites, panels and UI are drawn after it and stay sharp |

All off (the default, or no resource) draws the same pixels as before. Opaque game shaders
on cut-out models get coverage too.

Measured on the engine's test patterns (software GPU): FXAA
cuts hard edge steps 2.2 to 2.7 times at 1x; `cutouts` cuts them 2.1 times on a fence
under 4x; `specular` 1 cuts the flicker of small chrome balls about 8 times.

Look first: far smooth metal gets brighter and broader highlights with `specular` (the
light of a highlight smaller than a pixel is spread over the surface); FXAA softens fine
world text a little. Compare screenshots with and without, and measure the cost on the
target GPU (skill `marionette-find-slowdown`): `cutouts` and `specular` add no pass,
`post` adds one full-screen pass per view.
