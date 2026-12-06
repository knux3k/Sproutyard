# Cameras: split screen, minimaps, monitors, layers

Several cameras in one frame (decisions 0413, 0414). All of it is scene data; the window,
`screenshot`, `observe_screenshot` and reference tests draw it the same way.

- `CameraView { rect: {x, y, width, height}, order }` on a camera draws it into that part of
  the window (fractions from the top-left corner: `{0, 0, 0.5, 1}` is the left half). Once
  any camera has one, the window shows only cameras with one, lowest `order` first; a later
  view covers earlier ones, and one whose camera clears with alpha 0 shows only what it draws.
  At most four.
- `CameraTarget { image, width, height }` draws the camera every frame into the image
  `camera:<image>`: use it in `MaterialTextures.base_color` on a plane (a monitor), a
  `UiImage` (a minimap) or a `Sprite`. It is never the window's camera. The picture shown is
  the one drawn the frame before; the first frame is not black.
- `RenderLayers { mask }`: on a model the layers it is in (none: mask 1); on a camera the
  layers it sees (none: all). Shadows, sprites, particles and UI ignore layers.
- `UiView { camera }` on a screen UI node draws it only in that camera's view, laid out at
  the view's size (one HUD per player); clicks are tested there too. Nodes without one go
  over the whole window.
- `--camera <id>` (window, `screenshot`) draws that camera alone on the whole image.

Recipes:

- Split screen: two cameras, `CameraView` halves, orders 0 and 1, a `UiView` HUD each.
- First-person weapon that never sinks into walls: the eye camera with `RenderLayers {1}` and
  `CameraView` full, order 0; a second camera at the same place, `CameraView` full, order 1,
  `RenderLayers {2}`, clear color alpha 0, near plane 0.01; the weapon's models in mask 2.
- Minimap: a top camera with an orthographic projection and `CameraTarget`, markers in a
  layer only it sees, a `UiImage` of `camera:<image>`.

Check: `observe_stats` after `observe_screenshot` lists `views` (camera, size, draw calls,
instances) for frames of several cameras. Examples: `examples/cameras-split.scene.json`,
`examples/cameras-monitor.scene.json`.
