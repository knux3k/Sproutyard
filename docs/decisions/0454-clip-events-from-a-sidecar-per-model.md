# 0454: Clip events from a file beside the model, fired once per pass

Date: 2026-12-10. Status: accepted. Package ANI-3.

## Context

Footstep sounds, hit frames and dust puffs must happen at a moment of a clip, whatever the
playback speed, direction or tick length. Unity puts animation events on the clip's import
settings and calls a method by name; Unreal has notifies in the montage or sequence. The
engine needs the same with deterministic timing, a file an agent can write, and delivery a
save cannot lose.

## Decision

- Marks live in a file beside the model: `knight.glb` reads `knight.animevents.json`
  (`"format": "sproutyard.animevents"`, version 1, `clips`: clip name to a list of
  `{name, time}`). Marks belong to clips and clips to the model, so one file serves every
  entity, with or without a graph. The file is read at load, on a live edit and on asset
  reload, never during a tick, and is refused (`anim.events_file`, `anim.events`, naming
  the file and a JSON pointer) when a clip is missing or a time is outside the clip.
  `project_validate` checks it against the model beside it; `anim_clips` lists the marks.
- A mark fires once per pass. A forward step covers clip times `[from, to)`, a backward
  step `(to, from]`; a looping layer that wraps covers the rest of the clip, at most four
  whole passes, then the start of the new one; a clip that does not loop fires its end on
  the step that reaches it and nothing while it holds. A mark a tick lands on exactly fires
  on the tick that leaves it, so a mark at 0 fires on the first tick of a fresh clip.
- Every layer and overlay layer with weight fires, each clip of a blend space with point
  weight too, carrying that weight; a script skips faint ones during cross-fades.
- Fired events are logged (`anim_event`: name, clip, time, weight) and written to the
  engine-owned component `AnimEvents { tick, events }` on the entity, at most 64 per tick.
  The script module hands them to `onAnimEvent(self, event)` at the start of the next
  tick (after the contact hooks, before `onMessage`), to the entity's script or, when the
  model has none, its parent's (a model under a capsule). Reading the component, not the
  event log, means a save taken between the firing tick and the script turn still delivers.
- Opt-in: a model without the file never gets `AnimEvents`, so every existing hash stays.

## Consequences

- Focuses: modularity (one file per model, no new component to add per entity), tokens
  (marks are listed by `anim_clips`, events are short), performance (a sorted list per clip,
  nothing for models without a file), no graphics change.
- A blend space whose clips differ in length and are not synced may repeat or skip a mark
  at the moment the layer wraps (its clips wrap at different times). Synced spaces, the
  usual locomotion case, are exact.
- Marks carry only a name and a time; a payload is a script table keyed by name.
