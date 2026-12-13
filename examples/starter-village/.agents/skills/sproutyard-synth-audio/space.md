# Rooms and walls: reverb zones and occlusion

Both are heard by the player only (decisions 0499, 0500): no system reads them, so the state
hash, the `sound` log and saves do not change.

A room: `ReverbZone {size: {x, y, z}, fade, decay, wet}` on any entity with a `Transform` or
`Position`. A box of `size` metres centred on the entity and turned with it; `fade` metres
outside it the zone fades out; `decay` is seconds to fall 60 dB (0.1 to 10: bathroom 1,
hall 2 to 3, cathedral 6); `wet` is the send level 0..1 (0.3 to 0.5 is a lot). Zones blend
where they overlap or fade. Spatial sources (with `SoundSpatial`) started while any zone
exists send to the one reverb; music and plain sources stay dry. Put a large quiet zone
around an outdoor level and louder ones in rooms, with `fade` about a doorway's depth.

```json
"ReverbZone": { "size": { "x": 20, "y": 6, "z": 30 }, "fade": 2, "decay": 2.5, "wet": 0.4 }
```

A wall: `SoundOcclusion {db, lowpass_hz}` on a source with `SoundSpatial`. While a collider
stands between it and the listener, it is `db` lower (12 thin, 24 thick) and its low-pass
closes to `lowpass_hz` (1000 is muffled), gliding over 0.15 s. Needs physics (rays). Every
collider blocks except sensors, the listener's own body (its entity and its parents) and
moving agents. At most 16 rays a frame, shared in turn, so many occluded sources are fine.

Check without ears:
- `audio_mix`: `occluded` true or false per source with the component (gain and
  `lowpass_hz` include it); `space {decay, wet, zones}` at the listener.
- `audio_render`: `voices.occluded` (now), `voices.rays`, `space`, and the `high` band
  falling far more than `low` behind a wall.
