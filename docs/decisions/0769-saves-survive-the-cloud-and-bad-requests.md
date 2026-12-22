# 0769: A local save is only lost when the cloud says it was deleted, and one bad request stops no other

Status: accepted. Amends 0213 (cloud sync), 0076 (saves) and 0611 (settings).

## Problem

A critical read of the whole engine found four ways to lose a player's data, each shown with
a failing test:

- `sync_dir` read "not in the cloud's manifest" as "deleted on another machine". An empty
  cloud, another account or a damaged manifest therefore deleted every synced local save,
  with no copy kept.
- A `save_request` with a bad slot name ended the reading of the event log before its
  position moved on, so every later autosave and request failed too.
- JSON has no NaN or infinity: such a number was saved as `null`, and the save then refused to
  load. It had already replaced the good one.
- A setting asked for on the tick that answered the one before (a dragged slider) was never
  answered, and neither was any later one. Rebinding had the same wait.

## Decision

- The cloud manifest carries a random-looking `id` and a `deleted` list; the local base
  remembers the id it synced with. A base of another manifest counts for nothing. A file
  missing from the manifest is deleted locally only when `deleted` names it; otherwise it is
  uploaded. The local copy is then renamed to `<name>.cloud-deleted`, not removed.
- A missing or unreadable manifest is made again from the files in the cloud; an unreadable
  base counts as none.
- A folder that cannot be read is an error, and a missing save with its `.bak` beside it is a
  write that was cut off: neither is a deletion. A file is read again right before it is
  replaced, and written with a flush before the rename.
- A conflict is settled through the put-aside copy: renamed over the save it is the cloud's,
  deleted it is the local one. A save deleted elsewhere but played on here is uploaded.
- Saves in parts (0623) are listed in `SyncReport.in_parts` and not synced: the file alone
  would not load elsewhere. The docs named the suffix `.save`; the slots' suffix is `.msave`.
- `Autosaver::after_step` handles every request and returns the bad ones' errors at the end.
- A save is checked before it is written: a value holding `null` that does not read back is
  refused as `save.value`, naming entity, component and field. The slot keeps its last save.
- A host answers a request written after the last answered one, once that answer's tick has
  run. `engine_settings::AnswerCleared` empties the answered request before any widget may
  write the next. A rebind request is emptied by the answer's held value, as a setting's is,
  because a recording keeps two equal answers in a row as one change.

## Alternatives

- Ask the player before each cloud deletion: the engine has no screen for it, and a kept copy
  gives the same way back.
- Write a NaN as 0 so the save loads: it hides the fault and changes the world silently.
- Check every number when capturing: costs time on the tick's thread. Looking for `null` in the
  finished JSON costs a walk on the writer thread, and only a suspect value is read back.

## Consequences

- Manifests and bases written before this have no id. The first sync gives one; a second
  machine whose save changed since may then see one conflict, with both copies kept.
- A simulation that has gone to NaN can no longer be saved. The problem is in the host's
  report and in the write result.
- The platform behind HTTP syncs against its local cache, which is as old as the last `pull`:
  a newer upload from another machine can still be overwritten there. It needs a version per
  file and a conditional upload; open.
- Saves in parts need a sync of their part files; open. Steam Auto-Cloud covers them.
