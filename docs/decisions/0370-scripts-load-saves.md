# 0370: Scripts load a save and read the slot list

Date: 2026-12-06. Status: accepted. Roadmap package SCR-7. Focuses 1 (modularity), 2 (limited
context), 3 (performance).

## Context

A script could ask for a save (`save_request`, decision 0076) but not for a load, and could
not see which slots exist, so a title screen with "Continue" and a save slot menu could not be
written as a kit. A load replaces the whole world from a file, and the slot list differs per
machine, so both must keep recordings, replays and lockstep sessions deterministic. Settings
(decision 0611) and rebinding (decision 0510) solved the same shape of problem: the request is
simulation, the host acts between ticks, the answer comes back as recorded input, and text
that differs per machine is drawn from tokens no system reads.

## Decision

1. **Asking**: the event `load_request` with `{ slot }` (scripts: `engine.load(slot)`). With
   no slot it loads the newest slot that would load, for "Continue". `engine.save(slot,
   label)` is the same as emitting `save_request`.
2. **The host** (`marionette_save::SaveHost`: the window with `--saves`, `scene_run` and
   `test_run` with `saves`) reads the requests after the tick that asked, as a scene change
   happens: first the saves that tick asked for, then the load (the writer is flushed first,
   so a save and a load in one tick load what was just saved). Loading is
   `marionette_save::load`: same game, same or older version, migrated, backup on damage.
3. **The answer is recorded input**: the direct action `save.load` for one tick, 1 loaded or a
   stable negative value per error code (-1 `save.not_found`, -2 `save.corrupt`, `save.io`
   or `save.format`, -3 `save.newer`, -4 `save.other_game`, -5 `save.bad_slot`, -6
   `save.migration`, -7 anything else). The events `save_loaded` and `save_load_failed` (with the stable code)
   go to the event log for agents and tests. A failed load leaves the world as it was.
4. **The slot list** is presentation: the host fills the unregistered resource `SaveSlots`
   (slot, label, tick, time saved, whether it would load) at start and after every write,
   load or delete. It is never registered, saved or hashed, and no system reads it. Text
   shows it through tokens drawn at draw time beside `{bind:}` and `{setting:}`:
   `{save:<slot>}` (the label, the slot name when it has none, or `Damaged`),
   `{save:<slot>.label}`, `.tick`, `.time` (UTC, `YYYY-MM-DD HH:MM`) and `.state` (`ready` or
   `damaged`); a slot with no file leaves the token as written. What a script may branch on reaches it as recorded direct actions:
   `save.slot.<slot>` (1 would load, -1 present but would not load, 0 or unset empty) and
   `save.slots` (how many would load). Scripts read them with `engine.saveSlot(slot)` and
   `engine.action("save.slots")`.
5. **Replays**: a recording holds the slot actions and load answers a session saw, so it
   replays to the same hashes without a save folder, on a machine with other slots. An exact
   load restores the input module's state, recording included, so the recording after a load
   is the save's own history plus what followed it, and replays from the scene's start. A
   migrated load drops module state, so a recording across it does not replay from the
   start. A replay runs without `saves`: with a host attached, that host's own slot list
   would be fed instead. "Would load" is judged from the header; a damaged body is found when
   loading, after the backup was tried.
6. **Headless runs** write synchronously (the writer is flushed after each request), so the
   slot actions arrive on the same tick on every run. Without `saves` there is no host: a
   load request is an event and nothing else, and no answer comes.
7. **Lockstep**: a session's runner hosts no saves, so a load request does nothing on any peer
   and every peer stays in step. A co-op game loads before the session starts; late join by
   snapshot carries the loaded world to the others.

## Rejected

- Letting scripts read `SaveSlots` itself: its labels and times differ per machine, so a
  script that copied them into hashed state would replay differently on another machine.
- Carrying the slot list as text in recordings: recordings hold numbers per action; widening
  the format for one feature costs every reader.
- Loading inside the simulation (`Sim::step`, like `SceneChange`): the save store is a host
  folder per player; the core stays free of save files.
