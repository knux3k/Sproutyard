# Post effects: grading, vignette, grain, lens, depth of field, sharpening, auto exposure, post shaders

Optional resources that change the finished picture of the world (REN-5, decisions 0388 and
0389). Each one is a resource of its own: add only what the look needs. A neutral value
draws the same pixels as leaving the resource out. Sprites and UI never change.

| Resource | Fields (neutral value) | Use |
| --- | --- | --- |
| `ColorGrading` | `exposure` stops (0), `contrast` (1), `saturation` (1), `temperature` -1 cool to 1 warm (0), `tint` -1 green to 1 magenta (0), `lookup` PNG strip ("") | a mood: warm sunset, cold night, washed-out flashback |
| `Vignette` | `intensity` 0 to 1 (0), `smoothness` 0 corners only to 1 from the centre | frame the view, a dream or a scope |
| `FilmGrain` | `intensity` 0 to 1 (0), `size` pixels | film or horror look; 0.1 to 0.3 is subtle |
| `ChromaticAberration` | `intensity` 0 to 1 (0) | cheap lens, damage, a hit flash |
| `Sharpen` | `amount` 0 to 1 (0) | crisper edges, mostly with `RenderScale` below 1 |
| `AutoExposure` | `min`, `max` stops (0, 0), `compensation` stops (0), `speed_up`, `speed_down` stops per second (0 = at once) | walking from a dark cave into daylight |
| `DepthOfField` | `focus_distance` metres, `aperture` blur in pixels of a 1080-row image of far things (0), `max_blur` pixels (0) | a photo mode, a cut scene, a menu over a blurred world; aperture 4 is gentle, 12 strong |
| `PostShader` | `shader` (name or `.wgsl`, ""), `params` up to 16 numbers | your own full-screen pass (outlines, scan lines, heat haze): docs/ai/SHADERS.md, "Post shaders" |

Order, always the same: post shader on the scene light, depth of field, bloom, then in one pass chromatic
aberration, exposure (`ToneMapping` times `AutoExposure` times grading), white balance,
contrast and saturation, the tone curve, the lookup image, sharpening, vignette, grain.
Add `ToneMapping` first: grading is judged on the tone-mapped picture.
Its curve is filmic (rich mid-tones, bright colours drift toward white and yellow); resource
`ToneCurve { kind: "Neutral" }` keeps hand-picked colours (no hue shift), `"Off"` only
clamps after exposure. Either draws through the floating-point image, as bloom does.

A lookup strip is N squares of N by N pixels side by side (256 by 16 or 1024 by 32), red
across a square, green down, blue from square to square, sRGB. Make an identity strip (each
pixel holds its own coordinates as colour), grade it in an image editor together with a
screenshot, and load the result. A strip of the wrong shape is a `render.asset` diagnostic; a post shader
that does not compile is `render.shader`, and the frame is drawn without it.

Auto exposure aims the average brightness at middle grey within `min`..`max` stops and moves
toward it at the given speeds in game time (a paused game holds it). It starts adapted.

Cost: with any effect, the world is drawn into a floating-point image first, as `Bloom`
does, and one full-screen pass replaces bloom's last one. On a software GPU at 1080p a
vignette alone costs next to nothing; sharpening, grading and a post shader cost the most;
every effect together added about 40% to the looks scene. Measure your scene (skill
`sproutyard-find-slowdown`).

Depth of field keeps `focus_distance` sharp and blurs nearer and farther things like a
camera lens; a sharp subject never smears into the blurred background, and a blurred
foreground spreads over what is behind it. Move `focus_distance` from a script to pull focus.
Above `max_blur` 24 it gets grainy. It turns single-pass stereo off, as bloom does.
