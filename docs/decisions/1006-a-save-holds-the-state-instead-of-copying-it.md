# 1006: A save holds on to the state instead of copying it

Date: 2027-01-01. Status: accepted. Builds on 0073 and 0076 (saves written on their own thread).

## Problem

A save's tick made the physics snapshot's bytes on the spot, and copied every fluid's state text
twice: from the working copy to the component, then into the save. With thousands of bodies that
was most of the time an autosave took from the tick. Most of those bytes are contact pairs, so
leaving out bodies that sleep or never move would gain little.

## Decision

- `Module::save_later` returns a `SavedState`: the bytes, or the work that makes them (`Later`, a
  closure that owns what it reads; in C terms a function pointer with its context). Its default
  calls `save`, so other modules are as before. `Sim::capture_state` uses it, and whoever builds
  the file (the save writer, the packer of a joining player's snapshot) makes the bytes first, so
  the state is let go of soon. `save_state` and rollback checkpoints still call `save`.
- `Physics` holds its state in an `Arc`, a counted pointer. A save takes one more reference. Every
  change goes through `Arc::make_mut`: in place while the count is one, and on a copy while a save
  still reads the state. So the game never waits for the writer and the save never sees a change.
  The copy shares the shapes and gets new pipelines, which hold only scratch buffers.
- `engine_core::shared_text::SharedText` is a string whose clones share their bytes.
  `FluidField.chunks`, `FluidAir.chunks` and `FluidFine.tiles` are lists of it. In scene files,
  saves, operations, scripts, the schema and replication it is a plain string, byte for byte.
  Game code that makes or keeps these lists as `Vec<String>` changes the type (`.into()`); reading
  an entry as `&str` still works.

## Measured

Release, a 4-core cloud machine, median of 45 saves, ms on the thread that ticks
(`cost_of_a_save_on_the_tick` in `engine-cli` `tests/save_later.rs`):

| World | Save before | Save now | Tick after it | Tick after it, save not begun |
|---|---|---|---|---|
| 4000 fixed, 200 moving boxes (4.4 MB of physics) | 4.8 | 1.1 | 1.7 | 3.5 to 4.0 |
| 3000 boxes in heaps (15 MB) | 10.6 | 0.9 | 11.5 | 13.7 to 16.4 |
| round-world/whole (15.6 MB ground shape) | 20.5 | 0.17 | 0.25 | 0.07 |
| 1024 x 1024 cells in waves (32 MB of text) | 89.5 | 74.0 | 0.2 | 0.2 |
| the same, no water changed since the last save | 2.5 | 0.04 | | |
| fluid-terrain, fluid-valley, weather-water | 0.2 to 0.4 | the same | 0.4 to 0.9 | the same |

The last column is the worst case: the next step comes before the writer has made the physics
bytes, so it copies the state first. That costs about half of what the bytes cost before, one tick
later. Making the bytes takes 3 to 5 ms for the first world and about 13 for the second, so a slow
writer or a large pile can meet it.

What is left of a save with much moving water is writing the changed chunks as text, about 2.3 ms
for each MB. That still runs on the tick.

## Checks

`engine-cli` `tests/save_later.rs`: a save written five ticks late equals one taken on the spot, and
the game goes on with the same state and physics bytes as one that never saved; the state hashes of
three fluid scenes, taken before the change. `SharedText` against a string: in `engine-core`, and in
the script conversions and the replication codec. No `unsafe`.
