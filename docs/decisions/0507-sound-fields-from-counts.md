# 0507: Sound fields: one emitter for many sources, from counts per cell

Date: 2026-12-07. Status: accepted (roadmap AUD-8).

## Context

A crowd of thousands, rain on a roof or a forest is not a thousand voices: it is one sound
whose level and width follow how many there are and where. Crowds (NAV-5) and weather
(WLD-14) will know counts per cell; the sound needs one seam both can feed, and a game must be
able to feed it before either exists.

## Decision

- **Counts are scene data.** Resource `SoundCounts { layers: [{ name, cell, cells: [{ x, z,
  count }] }] }`: named grids on the ground plane (X and Z), square cells of `cell` metres,
  integer counts, cells not listed count zero. Hashed and saved like any resource; a module
  or the game writes it (`SoundCounts::set`), an agent with `resource_set`.
- **The emitter.** Component `SoundField { sound, count_from, radius, volume, full }`. The
  package named the first three; `volume` and `full` say how a count becomes a level. The
  count is the sum of the cells of layer `count_from` whose centre lies within `radius` of
  the entity. Level: `volume * sqrt(min(count, full) / full)`, since unrelated sources add in
  power (a quarter of the people, half the level). More than `full` is no louder, so a
  game's numbers cannot blow the mix up.
- **Width.** Heard from the nearest point of its round area: inside the radius the point is
  the listener (no pan, all round, full level by the distance curve); outside, the nearest
  edge, so a square across the road pans and fades like a source that size. `SoundSpatial`
  and `SoundBus` on the entity apply as for any source.
- **Presentation in the player.** Like `Music`, the player keeps one looping voice per field
  (fields come and go with their entity) and hears it every frame from its count, so it
  needs no `sound` event and no system in the tick. A field's voice ranks with every other
  voice (decision 0506).
- **Reports.** `audio_mix` lists each field with `field` (its count), marks sources past the
  default voice limit `silent`, and gives `voices { real, silent, fields, grouped }`;
  `audio_render` gives `fields` and `grouped` in `voices`.

## Alternatives

- A count field on the component: the count belongs to whoever simulates the crowd, and one
  grid serves many fields.
- Counts in floats or per entity: cells are integers like every grid of the world modules,
  and an entity per crowd member is what fields replace.
- Several layered loops by density (a few voices, a murmur, a roar): a later refinement on top
  of one level; the seam stays the same.

## Focuses

Modularity: one component and one resource, off unless used; crowds and weather feed it
without knowing about sound. Tokens: a field is one line in `audio_mix`. Performance: one pass
over a layer's cells per field per frame; a field is one voice however many it stands for.
Graphics: none.
