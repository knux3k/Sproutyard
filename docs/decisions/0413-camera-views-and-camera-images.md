# 0413: Camera views in the window and camera images

Date: 2026-12-06. Status: accepted. Focuses 4 (graphics), 1 (modularity), 3 (performance),
2 (context). Roadmap package FRM-3.

## Context

The window, screenshots and reference images drew one camera: the lowest id, or the one a
caller named. Split screen, a minimap, a security monitor or a mirror needed a camera that
draws into part of the window or into an image, and screen UI that belongs to one player's
view. Camera shots (decision 0286) already drew extra poses into images in the same frame as
the main view, but only when game code asked, only with a perspective lens, and only for
sprites and screen UI.

## Options

1. One render pass per view into the window's own target, with a viewport and scissor per
   view. No extra memory, but the post chain (render scale, foveation, bloom) and every pass
   that clears or sizes by the target would need a rectangle, in the hottest code.
2. Draw each camera view into an image of its rectangle's size, then put the images together
   in the window with screen UI quads. Every pass stays as it is; costs one color, depth (and
   multisample) texture per view and one full-window quad pass.
3. Leave it to games: camera shots every frame and UI images. No layers, no lens choice, and
   the first frame black.

## Decision

Option 2, built on the shot machinery's ideas (decision 0286).

- **Components** (presentation; no system reads them): `CameraView { rect, order }` with
  `rect` a `ViewRect` in fractions of the window from its top-left corner; `CameraTarget
  { image, width, height }`, shown as the image `camera:<image>`; `UiView { camera }` ties a
  screen UI node to one camera's view. The package text named `game:<name>` and `size`:
  `game:` names CPU images the game owns (decision 0184), so camera images got their own
  prefix, and width and height are plain fields as in `ShotRequest`.
- **One record per frame.** `marionette_render::camera_views::CameraViews` (owned by the
  window loop and by `Offscreen`) makes the textures and calls `Renderer::render_layout`
  once: each camera view into its own image, a window view that draws no world but whose
  screen UI starts with the views' images in their rectangles (lowest order first, alpha
  blended, so a camera that clears with alpha 0 overlays the ones before it), the camera
  images, then the caller's shots. Per-frame work (culling, shadows, light lists, instance
  upload) is shared, as for stereo and shots. Shadows follow the first view.
- **UI**: a camera view draws the nodes tied to it, laid out at its own size; the window
  view draws the nodes tied to no camera. Mouse clicks on a tied node are tested in its
  view's rectangle. Without any `CameraView` a `UiView` node draws as if it had none.
- **Camera images** keep two textures and alternate, as camera screens do: a frame draws one
  while models, sprites and UI show the other (the picture is one frame old), so an image may
  show itself. An image seen for the first time is drawn once in a submission of its own
  before the frame, so the first frame (and every reference image) shows it. Models show it
  through `MaterialTextures`: the renderer keeps the current picture per name and makes the
  bind groups that use one again when it moves.
- **Choosing the window's camera**: without an id, `pick_camera` passes over cameras that
  only draw an image. A camera named by id (`--camera`, `screenshot --camera`) is drawn alone
  on the whole image, camera views off.
- **Bounds**: at most four camera views (by order) and, with the window view and the
  caller's views, `MAX_VIEWS` (8) views a frame: camera images past that are not drawn.
  Sizes are clamped to 16..4096. Textures of cameras that went away are dropped the next
  frame, all of them on a frame that needs none (leak check `leaks` covers it).
- **Cost**: a frame of one camera with no camera images and no `RenderLayers` on that camera
  takes the path it took before: same draws, same `RenderStats`, same pixels (all reference
  images unchanged on the same machine). `perf_suite` render cases (showcase, looks, sprites,
  job swarm at 1080p, release, software renderer) against main: identical state and image
  hashes and allocations per frame; CPU record times moved both ways by up to 0.06 ms,
  within this machine's noise. `observe_stats.views` lists per view its camera,
  size, draw calls and the instances its layers let it see (`Renderer::view_costs`).

## Consequences

- Split screen, minimaps (`examples/cameras-split.scene.json`) and monitors
  (`examples/cameras-monitor.scene.json`) are scene data; tests in
  `crates/marionette-render/tests/camera_views.rs` and `crates/marionette-agent/tests/camera_stats.rs`.
- Each camera view costs its own targets at its size; with bloom or render scale it gets its
  own internal and bloom images as any screen view does.
- Not done: the editor and the OpenXR loop still draw one camera; sprites, particles and
  world panels are seen by every camera; a camera view's picture is not antialiased again
  when placed (it is drawn at its exact pixel size, so nothing is scaled). Camera shots past
  the view limit in a frame of many views show their previous picture.
