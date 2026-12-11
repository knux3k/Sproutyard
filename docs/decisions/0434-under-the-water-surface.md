# 0434: Under the water surface, the frame's fog becomes the water's

Date: 2026-12-11. Status: accepted. Focuses 4 (graphics), 3 (performance), 2 (tokens).
Roadmap package WLD-5.

## Context

When the camera goes below a water surface, everything it sees should be tinted and fade
into the water's colour with distance. The water surface itself only draws its own pixels:
the rocks and fish below it are drawn by the opaque phase, which knows nothing of water.

## Options

1. A full-screen pass after the world that fogs by the depth copy: another pass, another
   image, and it would fog the sky seen through the surface twice.
2. Every lit shader asks "am I under water?" per pixel: a cost in the hottest shader for a
   rare case.
3. The renderer already fogs every lit pixel by distance (decision 0063). While the eye is in
   a water body, the frame's fog is the water's: colour `deep`, density `under_fog`, no
   height falloff.

## Decision

Option 3.

- The body of a `Water` is the box under its model: the `plane` primitive's unit square in
  the entity's own space, scaled and turned by its transform, from the surface down `depth`
  metres. When a frame is recorded (only then is the drawn camera known), the eye of its
  first view is tested against each body, in entity id order; the first that holds it sets
  the frame's fog to (`deep`, `under_fog`) and drops the height fog (decision 0397) for that
  frame. Nothing else changes: lights, sky and post are as above the surface. The background
  (clear colour or sky) is not fogged, so a scene that can be seen from below should have
  the water plane cover it.
- Presentation only: the test reads transforms, writes nothing to the world, and a scene
  without `Water` keeps its fog.
- Several views share one fog per frame (the lights uniform is per frame): the first view
  decides, so a split screen with one player under water and one above fogs both, and both
  eyes of a headset follow the first. Listed as unchecked.
- Buoyancy is not part of `Water`: a game puts PHY-11's `FluidVolume` (or a simulated field)
  where its water is, so that what floats and what is drawn are each one component a game
  can use alone. The `water` example puts the `FluidVolume` on its own entity, since the box
  is centred on its entity and its top is the surface.

## Focuses

Graphics: diving reads as being in water. Performance: one box test per water entity per
frame, no pass, no shader branch. Tokens: no extra component; two numbers on `Water`.
