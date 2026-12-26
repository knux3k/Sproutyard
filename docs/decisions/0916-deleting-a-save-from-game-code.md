# 0916: Game code can delete a save slot (`delete_request`)

Status: accepted. Builds on 0370 (the save host) and 0076 (`save_request`).

## Problem

A game can ask the host to save (`save_request`) and to load (`load_request`), but it has no
way to delete a slot. A slot menu with a "Delete" button had nothing to call. A delete removes
a player's files, so it must never reach anything other than that slot. It must also never
run again when a recording of the session is played back.

## Decision

- A script calls `engine.deleteSave("<slot>")`, which records the event `delete_request` with
  detail `{slot}`. Rust code pushes the same event. The host acts on it after the tick, like the
  other two requests.
- The host removes only `<slot>.msave`, `<slot>.msave.bak` and the `<slot>.parts/` folder, all
  in its own save folder (`SaveStore::delete`). The name must first pass `check_slot`: 1 to 48
  of `a-z 0-9 _ -`, starting with a letter or a digit. So `/`, `\`, `.`, `..`, a drive letter
  or an absolute path is refused before any path is built. Removing a symbolic link removes the
  link, not what it points to (`std::fs::remove_file` and `remove_dir_all` don't follow it).
- A request without a slot deletes nothing. There is no "delete all" and no "delete newest".
- Deletes are off unless the runner says the run is live play (`SaveHost::allow_deletes`):
  - The window and the headset allow them, except when they are fed an input file (`--input`).
  - `scene_run` and `test_run` allow them unless they are fed an `input` file. Their folder
    always lies inside the project.
  - A web page allows them. Its folder is the page's own storage, and a page doesn't replay
    into it.
  - The packaged game's `--replay` has no save host at all, as before.
  A refused delete is recorded with code `save.not_live`, and nothing is removed.
- Order after a tick: the tick's saves are queued, then the writer is flushed (so a write still
  queued for the slot can't create it again afterwards), then the deletes run in request order,
  then any load request. A delete followed by a load of the same slot in one tick finds no slot.
- The answer is the recorded slot input: `save.slot.<slot>` becomes 0 and `save.slots` drops by
  one if the slot would have loaded. A replay therefore sees the same values without a save
  folder. The events `save_deleted` (`slot`, `existed`) and `save_delete_failed` (`slot`,
  `code`, `error`) are there for agents and tests. Deleting a slot that has no file counts as
  done, with `existed: false`.
- At most 16 delete requests are carried out per tick. Further requests in that tick are refused
  and noted as one problem, so a script in a loop can't stall a frame on file removals.

## Consequences

- A game asks the player to confirm a delete itself. The engine deletes at once.
- A recording that contains deletes, replayed with a save folder, leaves that folder as it was.
  Its slot values come from the recording.
- No `unsafe`.

## Tests

- `script_e2e::a_delete_request_removes_only_its_own_slot_and_a_replay_deletes_nothing`. One slot
  is deleted and its neighbour stays. `../outside` and a name containing `/` are refused, and so
  is a request without a slot. Files beside the save folder survive. The recording of the session
  fed back with a save folder deletes nothing.
