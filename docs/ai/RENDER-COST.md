# Render cost controls

What lowers the GPU and render-CPU cost of a frame, how to turn each on, and its proofs. Read
when a scene is too slow to draw or a headset frame is over budget. Budgets and general
measuring: [PERFORMANCE.md](PERFORMANCE.md).

| Control | Default | Changes pixels | Decision |
| --- | --- | --- | --- |
| Frustum culling | on | no (tested identical) | 0080 |
| `LevelOfDetail` resource | off | slightly, far away | 0080 |
| `OcclusionCulling` resource | off | no (tested identical) | 0418, 0419 |
| 4x MSAA (`--msaa 4`, window always) | on | anti-aliasing | 0005 |
| `AntiAliasing` resource | off | softer cut-out edges, calmer highlights, FXAA at 1x | 0383, 0384 |
| `AmbientOcclusion` resource | off | darker corners and contact (adds cost) | 0386, 0387 |
| `DepthOfField` resource | off | blur nearer and farther than the focus (adds cost) | 0390 |
| `RenderScale` resource | off | softer below 1, cleaner above 1 | 0081 |
| `Foveation` resource (headsets) | off | edges of the view only | 0082 |
| DLSS | not available | | 0083 |

## Frustum culling

Always on. Instances outside every view are not drawn in views; those inside a shadow volume
(directional shadow box, range of a light with `CastShadows`) still draw into shadow maps.
Each sun shadow cascade draws only the casters inside its own volume (decision 0102).
Skinned and morphed parts are not culled. `RenderStats.culled` counts what views skipped;
`RenderStats.shadow_instances` counts instances drawn into shadow maps.
Compare with `sproutyard bench <scene> --no-cull`.

## Occlusion culling

```bash
sproutyard op resource_set '{"scene":"s.scene.json","resource":"OcclusionCulling","value":{"resolution":128,"min_size":0.1,"max_occluders":64}}'
```

Each frame the `max_occluders` largest opaque parts on screen (at least `min_size` of its
height, at most 512 triangles, no game shader, cut-out or see-through) are drawn into a
`resolution`-wide depth image on the CPU; a part whose box is behind it everywhere is not
drawn in views. Shadow maps keep it. Pays off indoors and in towns; in open scenes it costs
a little and saves nothing. `RenderStats.occluded` and `observe_frame` `instances_occluded`
count what it hid. Proof: `cargo test -p engine-render --test occlusion` (building interior,
every frame identical, under a third drawn).

## Level of detail

```bash
sproutyard op resource_set '{"scene":"s.scene.json","resource":"LevelOfDetail","value":{"medium_below":0.2,"low_below":0.06,"hide_below":0.0}}'
```

Sizes are a part's bounding-sphere diameter over the screen height (1.0 fills it). Parts of 64
or more triangles get levels at about 1/2 and 1/4 of their triangles when the model loads
(feature `lod` of `engine-render`, on by default). `hide_below` above zero hides tiny far
parts in views. Both eyes use the level picked from the first view.

## Edge quality

```bash
sproutyard op resource_set '{"scene":"s.scene.json","resource":"AntiAliasing","value":{"post":true,"cutouts":true,"specular":1.0}}'
```

Multisampling smooths triangle edges only. `cutouts` gives cut-out materials (leaves,
fences, hair) edges from their alpha under multisampling (alpha to coverage); `specular`
roughens shiny surfaces where the normal changes within a pixel, so highlights stop
sparkling; `post` runs one FXAA pass over the world picture of a 1x frame (sprites and UI
after it). Each is idle where it cannot help (`cutouts` at 1x, `post` when multisampling),
so one setting serves every quality preset. On test patterns (`tests/edges.rs`): FXAA cuts
hard edge steps 2.2 to 2.7 times, `cutouts` 2.1 times on a fence under 4x, `specular` 1 cuts
the flicker of small chrome balls about 8 times relative to their light.

Cost at 1920x1080 (software GPU, 4 cores, `sproutyard bench`, p50 of 100 frames, twice): on
`examples/edges.scene.json` at 4x, 84 to 90 ms without; `cutouts` and `specular` stay within
that noise (no extra pass; a pipeline variant and a uniform branch). At 1x, 49 ms without,
67 with `post`: the FXAA pass is about 17 ms on the software GPU, where every full-screen
pass is slow; on a desktop GPU expect a fraction of a millisecond. Measure on the target.

## Ambient occlusion

```bash
sproutyard op resource_set '{"scene":"s.scene.json","resource":"AmbientOcclusion","value":{"radius":0.5,"intensity":1.0,"quality":"Medium"}}'
```

Adds cost rather than saving it (REN-4, decisions 0386 and 0387): per view, a depth pass of
the opaque models at half size, the occlusion pass and two blur passes at half size.
`quality` picks 6, 12 or 24 depth samples per pixel and a blur of 2, 3 or 5 taps each side.
Off (or `intensity` 0) it costs nothing. While it is on, headset frames draw each eye in
its own pass.

Cost at 1920x1080 (software GPU, 4 cores, `sproutyard bench --msaa 4`, p50 of 60 frames,
twice) on `examples/ambient-occlusion.scene.json`: 100 to 103 ms without; `Low` 149 to 150,
`Medium` 166 to 172, `High` 180 to 190. The software GPU makes every full-screen pass slow;
expect a small fraction of that on a desktop GPU. Measure on the target.

## Depth of field

```bash
sproutyard op resource_set '{"scene":"s.scene.json","resource":"DepthOfField","value":{"focus_distance":6.0,"aperture":8.0,"max_blur":16.0}}'
```

Adds cost (REN-6, decision 0390): per view, a pass at half size that averages colour and
works out each texel's blur from depth, a 48-sample gather at half size into a near and a
far field, and a full-size pass that blends them over the sharp image. The cost does not
depend on the settings, only on the image size. Off (or `aperture` or `max_blur` 0) it costs
nothing. It takes the HDR path, so headset frames draw each eye in its own pass.

Cost at 1920x1080 (software GPU, 4 cores, `sproutyard bench --msaa 4`, p50 of 60 frames,
twice) on `examples/depth-of-field.scene.json`: 80 to 88 ms without, 192 to 197 with. By
pass (`--gpu-passes`): prepare 6, gather 58, blend 16 ms; the rest is the HDR path (the
world into a floating-point image, then a full-size composite), which bloom takes too. The
software GPU makes every full-screen pass slow; expect a small fraction of that on a
desktop GPU. Measure on the target.

## Decals

Adds cost (REN-7, decisions 0391 and 0392): each lit pixel walks the decals whose boxes
reach its grid cell (at most 64), so many large boxes over the same pixels cost most. No
decal: nothing is spent. Cost at 1920x1080 (software GPU, 4 cores, `sproutyard bench`, p50
of 60 frames, twice) on a wall of overlapping 0.3 to 0.4 m marks: 48 to 50 ms without; 64
decals 57 to 62; 512 decals 106 to 119. Binning adds about 0.15 ms of CPU at 512.

## Render scale and upscaling

```bash
sproutyard op resource_set '{"scene":"s.scene.json","resource":"RenderScale","value":{"scale":0.75,"sharpness":0.3}}'
```

The world is drawn at `scale` times the output size (0.5 to 2.0) and resolved to it; UI stays
at full resolution. Below 1: Catmull-Rom clamped against ringing, plus `sharpness` (0 to 1).
Above 1: supersampled and box-filtered down (cleanest edges, costs about `scale` squared).

The resolve is one extra full-size pass per view (about 0.2 to 0.35 ms for two 2160x2160 eyes
on a desktop GPU), so scale pays only when shading the world costs more than that: on a
desktop GPU, 0.5 saved 26% on a bloom scene and 0.75 broke even; on a light scene 0.75 was
slower. Measure your scene before keeping it (numbers in proofs/render.md).

## Foveated rendering

```bash
sproutyard op resource_set '{"scene":"s.scene.json","resource":"Foveation","value":{"inner_radius":0.7}}'
```

Outside an ellipse (`inner_radius` of the half width and height) every other 2x2 pixel quad is
not shaded and is filled from its neighbours. For headset views; combine with `RenderScale`
freely (with scale below 1 the periphery is upscaled bilinearly). wgpu has no variable-rate
shading, so this is done with a depth mask. Without `RenderScale` it adds a copy pass, so it
pays only where edge shading is costly; on the small example scenes it was slightly slower.

## Proofs

In [proofs/render.md](proofs/render.md#culling-and-level-of-detail-decision-0080) and
[desktop GPU numbers](proofs/render.md#render-cost-on-a-desktop-gpu-decisions-0080-to-0082).
