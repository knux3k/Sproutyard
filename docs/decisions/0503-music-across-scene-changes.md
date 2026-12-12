# 0503: Music that goes on across a scene change, and cross-fades

Date: 2026-12-12. Status: accepted (roadmap AUD-7).

## Context

A `SceneChange` (decision 0176) replaces the whole world after a tick. Music lived in the old
world, so the player stopped its stems and the next scene's `Music` started them again from
the top, fading in from silence: a gap and a restart at every level change, though the next
level usually plays the same piece. Games also need to hand over from one piece to another.

## Decision

- **Match by stems.** After a change, the audio module's `carry_over` (decision 0348) pairs
  each `Music` of the new scene with a still sounding `Music` of the old one whose layers name
  the same sounds in the same order, in id order, each old piece once. Ids differ between
  files, so the stems are the identity, not the id. The new piece takes the old layer
  levels and, when both have `MusicCues`, the old `MusicBar` (decision 0504) without its
  cross-fade request. What the new file asks for (`intensity`, `playing`, `volume`) stays
  the new file's; with cues an intensity change then lands on the next bar line.
- **The player hands the stems over.** A followed piece whose entity is gone gives its
  playing stems to a new piece with the same stems on the same bus, sounding, not yet
  followed. Nothing stops or starts in kira, so the output is the same bytes as music that
  never left its scene (measured: `music_flow` test, identical frames).
- **Other stems start afresh**, as before: the old piece stops, the new one starts.
- **Cross-fade** is two `Music` fades: the piece asked to hand over stops playing and the
  target starts, each over its own `fade`. Requested with `audio_music {crossfade_to}`; on a
  piece with `MusicCues` it waits for the next bar line (`MusicBar::crossfade_to`), without
  cues it happens in the edit.

## Alternatives

- Entities that survive a change (left open by CORE-5): needs an id rule for every module;
  music only needs its playing state, which the stems identify.
- Music as a resource rather than a component: breaks every scene with `Music` and the
  existing `audio_music` targets.
- Keep the stems by entity id: ids are per file, so a level would have to reserve ids.

## Focuses

Modularity: uses the module carry-over seam; no change for scenes without music.
Tokens: nothing new to read; the carry is silent unless it matters. Performance: one pass
over the old and new music at a change. Graphics: none.
