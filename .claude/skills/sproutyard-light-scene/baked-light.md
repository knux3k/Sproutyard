# Baked light: rooms lit through doors and windows

Indoors, `AmbientLight`, `SkyLight` and `Environment` light every corner the same and never
take the colour of what the light bounced off. A light probe grid fixes that for a room
that does not change: bake it once, and everything in the room, moving or not, is lit by the
light the walls and floor pass on.

1. One entity at the room's centre with `LightProbes`:
   `{"extent": {"x": 2.7, "y": 1.3, "z": 2.7}, "spacing": 0.9, "file": "room.light", "bounces": 2}`.
   `extent` is half the room, kept a little inside the walls: a probe inside a wall darkens
   what is near it. `spacing` 0.5 to 1.5 m; at most 64 probes per axis, 8192 in all.
   `bounces` 2 also lights the walls from the grid (1 to 4). One grid per scene.
2. `NotBaked {}` on everything that moves (a ball, a door, a character, a cart), so its
   shadow and colour are not baked where it stood.
3. `sproutyard op light_bake '{"scene": "scenes/room.scene.json"}'` writes `room.light`
   beside the scene (a few seconds; the same bytes on the same machine). Bake again after
   moving walls, lights or colours: `light_bake` with `"check": true` answers `current`,
   `stale`, `missing` or `damaged` without drawing.
4. Measure with `observe_look`: a ball in the dark half of the room should take the colour
   of the sunlit floor.

Inside the grid (fading out over one spacing outside it) the grid replaces the ambient and
environment light; direct lights, shadows and reflection probes stay as they were. With no
bake file the scene draws as without the grid. Game shaders read it with
`grid_light(world_pos, normal)` (rgb light, a = weight).

Cost: three texture reads per pixel inside the grid; nothing for a scene without one.
Light leaks through walls between rooms: one grid per room, or walls a spacing thick.
