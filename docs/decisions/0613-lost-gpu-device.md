# 0613: A lost GPU device is not a crash

Date: 2026-12-02. Status: accepted. Focuses 3 (performance), 4 (graphics).

## Context

A driver reset, a GPU removed from a laptop dock or a driver update while playing loses the
wgpu device. wgpu turns later errors on a lost device into no-ops and calls a device-lost
callback; the window loop never listened, so a game drew nothing or stopped on the next
surface error (roadmap SHP-2, step 5).

## Decision

- `marionette_render::device_lost::DeviceWatch` sets the callback on every device the
  window opens and keeps the reason behind a lock.
- The window loop checks it once a frame, before the ticks. When lost, it keeps the window
  (fullscreen and size stay), drops the surface, renderer and device, and opens new ones
  through the same start path as the first frame. GPU assets load again from the world, as
  after a scene change. The simulation is not touched, so ticks and hashes go on.
- After three new devices in one run it stops with `render.device_lost` ("the graphics
  device was lost (reason); ...", fix: update or restart the driver). A packaged game shows
  it in the error box and writes a crash folder of kind `error` (decision 0612).
- `WindowHooks::started(gpu)` tells the hooks the GPU name each time a device opens (the
  crash keeper records it).

## Consequences

- Only the loss of the device is handled. A window whose surface is lost still closes the
  run (`CurrentSurfaceTexture::Lost` means the window was destroyed from outside).
- The first frames after a new device pay for pipeline and texture loads again.
- Proof: `device_lost` unit test (a destroyed device is seen as lost; needs a GPU adapter,
  lavapipe in CI). A real driver reset in a window is an owner check.
