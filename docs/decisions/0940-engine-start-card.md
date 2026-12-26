# 0940: A skippable "Made with Sproutyard" card when a packaged game starts

Status: accepted. Builds on 0614 (the game's face), 0552 (loading off the frame), 0190 (OpenXR),
0915 (packaged window flags) and 0917 (`CloseNotice`).

## Problem

Other engines show a short engine card when a shipped game starts. The engine had none. A card
must not make the start slower, must not run the game underneath, and in a headset must stay
comfortable: the view keeps following the head, nothing is fixed to the face.

## Decision

- A packaged game shows the card before its first tick, in a window or a headset. It is on
  unless the game sets `"title_card": false` under `package` in `marionette.json`. The packager
  writes `"title_card": false` into the manifest only then, so other manifests do not change.
  `run --title-card` and `xr --title-card` show it in development.
- Look: a dark ground, a small sprout mark of four bars, "Made with" over the engine's name
  (from `brand.toml`) in the built-in sans. It is painted on the CPU at the target's size
  (`engine_assets::card_image::paint`, a few milliseconds), so a window and a headset show the
  same picture and the picture is checked without a GPU.
- Timing (`engine_render::title_card::CardTimer`): fade in 0.4 s from the ground colour, hold
  1.4 s, fade out 0.4 s to the game. The hold lasts while the first frame's models still stream
  in, up to 8 s from the first card frame, so the card covers start-up work instead of adding to
  it. A later loading wait (shaders compiled on several cores) can hold it the same way.
- The card's clock moves at most 50 ms a frame, and in a headset it waits on frames the runtime
  does not show, so a slow first frame (pipelines built on a slow GPU) or a headset off the face
  holds the card instead of using it up unseen.
- Any key, click, touch, pad button, controller button, trigger, grip or pinch skips it: a 0.2 s
  fade from where it is. Escape skips the card instead of closing the window. What the player
  presses while it shows goes nowhere, so the skip press is not the game's first input. Mouse
  movement made under it is dropped too, so a mouse-look game does not turn on its first tick.
- No tick runs while it shows, so the game's world, sounds and timers wait; the time it showed
  is not owed to the simulation afterwards.
- A close under the card (the window's button, or the runtime ending a headset session) ends the
  game at once, also with a `CloseNotice` (0917): no tick has run, so there is nothing to save,
  and the game has no tick to answer in.
- Window: the world frame is still prepared and drawn under the card, so pipelines and models
  are ready when it lifts. The card is one full-screen triangle laid over the finished frame.
- Headset: the card is an OpenXR quad layer of its own, 1.2 m wide, 2 m ahead of where the head
  looks along the floor when it first shows, level with the head. The runtime places a layer at
  every display refresh, so the card stays still in the world even when a frame of ours is late.
  While it shows, the frame holds only that layer (dark all around) and the eyes are not drawn;
  the world is still prepared, so its models stream in. The fades go to and from black.
- A bounded run (`play_at` with ticks: a device check) and a replay show no card: they look at
  the game.
- The game's own splash image (0614) still shows first, until the first frame, which is the
  card's.

## Consequences

- A packaged game reaches its first tick about two seconds later unless the player presses
  something or the game turns the card off. Loading that used to happen during the first ticks'
  frames now happens under the card.
- A web page runs its own loop (`engine-web`) and shows no card yet.
- No `unsafe`: the headset layer wraps the runtime's images with the reviewed `gpu::wrap_image`.
